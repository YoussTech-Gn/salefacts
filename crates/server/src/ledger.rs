//! Read the ledger table the outbox writes.
//!
//! [`outbox::Outbox::pending`] omits events already marked sent. A sent event is
//! still a fact, so the merchant view reads `ledger` itself. The integration
//! test writes through the outbox and reads back here, which is what fails if
//! the stored row shape changes.

use std::path::Path;

use ledger_core::{DeviceId, Event, EventId, Fact, InvalidEvent, ItemId, Money, OrderId, Quantity};
use rusqlite::{Connection, OpenFlags};

use crate::error::Error;
use crate::status::{OrderStatus, orders_from_events};
use crate::stock::Stock;

pub fn load_orders(path: &Path) -> Result<Vec<OrderStatus>, Error> {
    Ok(load_snapshot(path)?.orders)
}

/// Orders and stock read from one consistent read of the ledger.
pub struct Snapshot {
    pub orders: Vec<OrderStatus>,
    pub stock: Stock,
}

pub fn load_snapshot(path: &Path) -> Result<Snapshot, Error> {
    if !path.is_file() {
        return Err(Error::MissingDatabase(path.to_path_buf()));
    }
    let events = read_events(path)?;
    let orders = orders_from_events(events.iter().copied()).map_err(Error::Conflict)?;
    let stock = Stock::from_events(events, &orders).map_err(Error::Conflict)?;
    Ok(Snapshot { orders, stock })
}

fn read_events(path: &Path) -> Result<Vec<Event>, Error> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    // A writer may be committing. Wait briefly instead of failing the page.
    conn.busy_timeout(std::time::Duration::from_secs(2))?;
    let mut stmt = conn.prepare(
        "SELECT device, sequence, kind, order_device, order_sequence, item, quantity, amount
         FROM ledger",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(Stored {
            device: row.get(0)?,
            sequence: row.get(1)?,
            kind: row.get(2)?,
            order_device: row.get(3)?,
            order_sequence: row.get(4)?,
            item: row.get(5)?,
            quantity: row.get(6)?,
            amount: row.get(7)?,
        })
    })?;
    rows.map(|row| decode(row?)).collect()
}

struct Stored {
    device: i64,
    sequence: i64,
    kind: String,
    order_device: Option<i64>,
    order_sequence: Option<i64>,
    item: Option<i64>,
    quantity: Option<u32>,
    amount: Option<i64>,
}

fn decode(row: Stored) -> Result<Event, Error> {
    let id = EventId::new(DeviceId::new(from_db(row.device)), from_db(row.sequence));
    let order = match (row.order_device, row.order_sequence) {
        (Some(device), Some(sequence)) => Some(OrderId::opened_by(EventId::new(
            DeviceId::new(from_db(device)),
            from_db(sequence),
        ))),
        (None, None) => None,
        _ => return Err(Error::Corrupt("missing order reference")),
    };
    let quantity = row
        .quantity
        .map(|units| Quantity::new(units).map_err(|_| Error::Corrupt("zero quantity")));
    let fact = match row.kind.as_str() {
        "ordered" => Fact::Ordered {
            item: ItemId::new(from_db(row.item.ok_or(Error::Corrupt("missing item"))?)),
            quantity: quantity.ok_or(Error::Corrupt("missing quantity"))??,
        },
        "paid" => Fact::Paid {
            order: order.ok_or(Error::Corrupt("missing order reference"))?,
            amount: Money::from_minor_units(from_db(
                row.amount.ok_or(Error::Corrupt("missing amount"))?,
            )),
        },
        "reserved" => Fact::Reserved {
            order: order.ok_or(Error::Corrupt("missing order reference"))?,
            quantity: quantity.ok_or(Error::Corrupt("missing quantity"))??,
        },
        "handed_over" => Fact::HandedOver {
            order: order.ok_or(Error::Corrupt("missing order reference"))?,
            quantity: quantity.ok_or(Error::Corrupt("missing quantity"))??,
        },
        "stock_received" => Fact::StockReceived {
            item: ItemId::new(from_db(row.item.ok_or(Error::Corrupt("missing item"))?)),
            quantity: quantity.ok_or(Error::Corrupt("missing quantity"))??,
        },
        _ => return Err(Error::Corrupt("unknown kind")),
    };
    Event::new(id, fact).map_err(|InvalidEvent::ZeroPayment| Error::Corrupt("zero payment"))
}

// SQLite integers are signed. The bit pattern round-trips every `u64`.
fn from_db(value: i64) -> u64 {
    u64::from_ne_bytes(value.to_ne_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ledger_core::{DeviceId, EventId, ItemId, Money, Quantity};
    use outbox::Outbox;

    fn event_id(device: u64, sequence: u64) -> EventId {
        EventId::new(DeviceId::new(device), sequence)
    }

    fn qty(units: u32) -> Quantity {
        Quantity::new(units).unwrap()
    }

    #[test]
    fn a_sent_event_stays_visible_and_large_ids_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.db");
        let opened = Event::new(
            event_id(1, 0),
            Fact::Ordered {
                item: ItemId::new(7),
                quantity: qty(1),
            },
        )
        .unwrap();
        let payment = Event::new(
            event_id(u64::MAX, u64::MAX),
            Fact::Paid {
                order: opened.order().unwrap(),
                amount: Money::from_minor_units(u64::MAX),
            },
        )
        .unwrap();
        {
            let mut outbox = Outbox::open(&path).unwrap();
            outbox.record(&opened).unwrap();
            outbox.record(&payment).unwrap();
            outbox.mark_sent(payment.id()).unwrap();
        }

        let orders = load_orders(&path).unwrap();
        assert_eq!(orders.len(), 1);
        assert_eq!(
            orders[0].payment,
            crate::status::Payment::Paid(Money::from_minor_units(u64::MAX))
        );
        assert_eq!(
            orders[0].reservation,
            crate::status::Reservation::NotReserved
        );
        assert_eq!(orders[0].fulfillment, crate::status::Fulfillment::Pending);
    }

    #[test]
    fn a_missing_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("absent.db");
        assert!(matches!(
            load_orders(&path),
            Err(Error::MissingDatabase(missing)) if missing == path
        ));
    }
}
