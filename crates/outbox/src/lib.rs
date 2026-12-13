//! Local ledger storage where each event is written together with its outbox entry.
//!
//! Recording an event inserts one row into `ledger` and one into `outbox` inside a
//! single SQLite transaction. A crash leaves both rows or neither, so a device
//! never promises to send an event it did not store, and never stores an event it
//! will forget to send.

use std::error::Error as StdError;
use std::fmt;
use std::path::Path;

use ledger_core::{DeviceId, Event, EventId, Fact, InvalidEvent, ItemId, Money, OrderId, Quantity};
use rusqlite::{Connection, TransactionBehavior, params};

#[cfg(test)]
mod crash_tests;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ledger (
    device         INTEGER NOT NULL,
    sequence       INTEGER NOT NULL,
    kind           TEXT NOT NULL CHECK (kind IN ('ordered', 'paid', 'reserved', 'handed_over')),
    order_device   INTEGER,
    order_sequence INTEGER,
    item           INTEGER,
    quantity       INTEGER,
    amount         INTEGER,
    PRIMARY KEY (device, sequence)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS outbox (
    position INTEGER PRIMARY KEY AUTOINCREMENT,
    device   INTEGER NOT NULL,
    sequence INTEGER NOT NULL,
    sent     INTEGER NOT NULL DEFAULT 0,
    UNIQUE (device, sequence),
    FOREIGN KEY (device, sequence) REFERENCES ledger (device, sequence)
);
";

#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    /// An event with this id is already recorded. Nothing was written.
    Duplicate(EventId),
    /// `mark_sent` named an event that has no outbox entry.
    UnknownEvent(EventId),
    /// A stored row does not describe a valid event.
    Corrupt(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Sqlite(e) => write!(f, "sqlite: {e}"),
            Error::Duplicate(id) => write!(f, "event {id:?} is already recorded"),
            Error::UnknownEvent(id) => write!(f, "event {id:?} has no outbox entry"),
            Error::Corrupt(why) => write!(f, "stored event is invalid: {why}"),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Error::Sqlite(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sqlite(e)
    }
}

pub struct Outbox {
    conn: Connection,
}

impl Outbox {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// Appends the event to the ledger and queues it for sending, atomically.
    pub fn record(&mut self, event: &Event) -> Result<(), Error> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_ledger(&tx, event)?;
        insert_outbox(&tx, event.id())?;
        tx.commit()?;
        Ok(())
    }

    /// Events not yet marked sent, in the order they were recorded.
    pub fn pending(&self) -> Result<Vec<Event>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT l.device, l.sequence, l.kind, l.order_device, l.order_sequence,
                    l.item, l.quantity, l.amount
             FROM outbox o JOIN ledger l USING (device, sequence)
             WHERE o.sent = 0
             ORDER BY o.position",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Row {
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

    /// Marks an event as delivered. Marking it again is not an error.
    pub fn mark_sent(&mut self, id: EventId) -> Result<(), Error> {
        let changed = self.conn.execute(
            "UPDATE outbox SET sent = 1 WHERE device = ?1 AND sequence = ?2",
            params![to_db(id.device().get()), to_db(id.sequence())],
        )?;
        if changed == 0 {
            return Err(Error::UnknownEvent(id));
        }
        Ok(())
    }
}

fn insert_ledger(conn: &Connection, event: &Event) -> Result<(), Error> {
    let id = event.id();
    let (kind, order, item, quantity, amount) = match *event.fact() {
        Fact::Ordered { item, quantity } => (
            "ordered",
            None,
            Some(item.get()),
            Some(quantity.get()),
            None,
        ),
        Fact::Paid { order, amount } => {
            ("paid", Some(order), None, None, Some(amount.minor_units()))
        }
        Fact::Reserved { order, quantity } => {
            ("reserved", Some(order), None, Some(quantity.get()), None)
        }
        Fact::HandedOver { order, quantity } => {
            ("handed_over", Some(order), None, Some(quantity.get()), None)
        }
    };
    let order = order.map(OrderId::opening_event);
    let result = conn.execute(
        "INSERT INTO ledger
            (device, sequence, kind, order_device, order_sequence, item, quantity, amount)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            to_db(id.device().get()),
            to_db(id.sequence()),
            kind,
            order.map(|o| to_db(o.device().get())),
            order.map(|o| to_db(o.sequence())),
            item.map(to_db),
            quantity,
            amount.map(to_db),
        ],
    );
    match result {
        Ok(_) => Ok(()),
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY =>
        {
            Err(Error::Duplicate(id))
        }
        Err(e) => Err(e.into()),
    }
}

fn insert_outbox(conn: &Connection, id: EventId) -> Result<(), Error> {
    conn.execute(
        "INSERT INTO outbox (device, sequence) VALUES (?1, ?2)",
        params![to_db(id.device().get()), to_db(id.sequence())],
    )?;
    Ok(())
}

struct Row {
    device: i64,
    sequence: i64,
    kind: String,
    order_device: Option<i64>,
    order_sequence: Option<i64>,
    item: Option<i64>,
    quantity: Option<u32>,
    amount: Option<i64>,
}

fn decode(row: Row) -> Result<Event, Error> {
    let id = EventId::new(DeviceId::new(from_db(row.device)), from_db(row.sequence));
    let order = || match (row.order_device, row.order_sequence) {
        (Some(device), Some(sequence)) => Ok(OrderId::opened_by(EventId::new(
            DeviceId::new(from_db(device)),
            from_db(sequence),
        ))),
        _ => Err(Error::Corrupt("missing order reference")),
    };
    let quantity = || {
        row.quantity
            .ok_or(Error::Corrupt("missing quantity"))
            .and_then(|q| Quantity::new(q).map_err(|_| Error::Corrupt("zero quantity")))
    };
    let fact = match row.kind.as_str() {
        "ordered" => Fact::Ordered {
            item: ItemId::new(from_db(row.item.ok_or(Error::Corrupt("missing item"))?)),
            quantity: quantity()?,
        },
        "paid" => Fact::Paid {
            order: order()?,
            amount: Money::from_minor_units(from_db(
                row.amount.ok_or(Error::Corrupt("missing amount"))?,
            )),
        },
        "reserved" => Fact::Reserved {
            order: order()?,
            quantity: quantity()?,
        },
        "handed_over" => Fact::HandedOver {
            order: order()?,
            quantity: quantity()?,
        },
        _ => return Err(Error::Corrupt("unknown kind")),
    };
    Event::new(id, fact).map_err(|InvalidEvent::ZeroPayment| Error::Corrupt("zero payment"))
}

// SQLite integers are signed 64-bit. The bit pattern round-trips every u64, but
// the stored values do not sort as unsigned, so nothing here orders by them.
fn to_db(value: u64) -> i64 {
    i64::from_ne_bytes(value.to_ne_bytes())
}

fn from_db(value: i64) -> u64 {
    u64::from_ne_bytes(value.to_ne_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(device: u64, sequence: u64) -> EventId {
        EventId::new(DeviceId::new(device), sequence)
    }

    fn qty(n: u32) -> Quantity {
        Quantity::new(n).unwrap()
    }

    fn all_four_kinds() -> Vec<Event> {
        let opened = Event::new(
            id(1, 0),
            Fact::Ordered {
                item: ItemId::new(7),
                quantity: qty(2),
            },
        )
        .unwrap();
        let order = opened.order();
        vec![
            opened,
            Event::new(
                id(1, 1),
                Fact::Paid {
                    order,
                    amount: Money::from_minor_units(u64::MAX),
                },
            )
            .unwrap(),
            Event::new(
                id(2, u64::MAX),
                Fact::Reserved {
                    order,
                    quantity: qty(1),
                },
            )
            .unwrap(),
            Event::new(
                id(u64::MAX, 3),
                Fact::HandedOver {
                    order,
                    quantity: qty(u32::MAX),
                },
            )
            .unwrap(),
        ]
    }

    fn open(dir: &tempfile::TempDir) -> Outbox {
        Outbox::open(&dir.path().join("ledger.db")).unwrap()
    }

    #[test]
    fn every_kind_survives_storage_unchanged_and_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        let events = all_four_kinds();
        for event in &events {
            outbox.record(event).unwrap();
        }
        assert_eq!(outbox.pending().unwrap(), events);
    }

    #[test]
    fn recorded_events_are_still_there_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let events = all_four_kinds();
        {
            let mut outbox = open(&dir);
            for event in &events {
                outbox.record(event).unwrap();
            }
        }
        assert_eq!(open(&dir).pending().unwrap(), events);
    }

    #[test]
    fn recording_an_event_twice_is_refused_and_leaves_one_copy() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        let event = all_four_kinds().remove(0);
        outbox.record(&event).unwrap();

        assert!(matches!(
            outbox.record(&event),
            Err(Error::Duplicate(dup)) if dup == event.id()
        ));
        assert_eq!(outbox.pending().unwrap(), vec![event]);
        crash_tests::assert_consistent(&outbox.conn, 1);
    }

    #[test]
    fn a_failure_after_the_ledger_insert_rolls_the_ledger_insert_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        outbox
            .conn
            .execute_batch(
                "CREATE TEMP TRIGGER refuse_outbox BEFORE INSERT ON main.outbox
                 BEGIN SELECT RAISE(ABORT, 'outbox refused'); END;",
            )
            .unwrap();

        assert!(outbox.record(&all_four_kinds()[0]).is_err());
        crash_tests::assert_consistent(&outbox.conn, 0);
    }

    #[test]
    fn a_sent_event_leaves_pending_but_stays_in_the_ledger() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        let events = all_four_kinds();
        for event in &events {
            outbox.record(event).unwrap();
        }
        outbox.mark_sent(events[0].id()).unwrap();
        outbox.mark_sent(events[0].id()).unwrap();

        assert_eq!(outbox.pending().unwrap(), events[1..].to_vec());
        crash_tests::assert_consistent(&outbox.conn, events.len());
    }

    #[test]
    fn marking_an_unrecorded_event_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        assert!(matches!(
            outbox.mark_sent(id(1, 99)),
            Err(Error::UnknownEvent(_))
        ));
    }
}
