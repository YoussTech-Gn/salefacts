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
    kind           TEXT NOT NULL CHECK (kind IN ('ordered', 'paid', 'reserved', 'handed_over', 'stock_received')),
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

CREATE TABLE IF NOT EXISTS operations (
    key      TEXT PRIMARY KEY,
    request  TEXT NOT NULL,
    response TEXT NOT NULL
) WITHOUT ROWID;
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
    /// The device has used every sequence number.
    SequenceExhausted(DeviceId),
}

/// What [`Outbox::record_operation`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    /// The key was new. Its events and this response are now stored.
    Recorded(String),
    /// The key was used before with the same request. Nothing was written.
    Stored(String),
    /// The key was used before with a different request. Nothing was written.
    KeyReused,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Sqlite(e) => write!(f, "sqlite: {e}"),
            Error::Duplicate(id) => write!(f, "event {id:?} is already recorded"),
            Error::UnknownEvent(id) => write!(f, "event {id:?} has no outbox entry"),
            Error::Corrupt(why) => write!(f, "stored event is invalid: {why}"),
            Error::SequenceExhausted(device) => {
                write!(f, "device {} has no sequence numbers left", device.get())
            }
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
        // Several handlers may write at once. Wait for the lock instead of failing.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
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

    /// Runs one caller operation at most once per `key`.
    ///
    /// `request` is the caller's canonical form of the request. A key seen
    /// before with the same `request` returns the stored response and writes
    /// nothing. With a different `request` it returns [`Operation::KeyReused`]
    /// and writes nothing. A new key calls `plan` with the next free sequence
    /// number of `device`, then stores the planned facts (as events of `device`,
    /// numbered from that sequence), their outbox entries, the key and the
    /// response in one transaction. `plan` may return no facts, which stores
    /// only the response.
    pub fn record_operation(
        &mut self,
        key: &str,
        request: &str,
        device: DeviceId,
        plan: impl FnOnce(u64) -> (Vec<Fact>, String),
    ) -> Result<Operation, Error> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let seen: Option<(String, String)> = tx
            .query_row(
                "SELECT request, response FROM operations WHERE key = ?1",
                params![key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })?;
        if let Some((stored_request, response)) = seen {
            return Ok(if stored_request == request {
                Operation::Stored(response)
            } else {
                Operation::KeyReused
            });
        }
        let last: Option<i64> = tx.query_row(
            "SELECT MAX(sequence) FROM ledger WHERE device = ?1",
            params![to_db(device.get())],
            |row| row.get(0),
        )?;
        let first = match last {
            None => 0,
            Some(last) => from_db(last)
                .checked_add(1)
                .ok_or(Error::SequenceExhausted(device))?,
        };
        let (facts, response) = plan(first);
        for (offset, fact) in facts.into_iter().enumerate() {
            let sequence = u64::try_from(offset)
                .ok()
                .and_then(|offset| first.checked_add(offset))
                .ok_or(Error::SequenceExhausted(device))?;
            let event = Event::new(EventId::new(device, sequence), fact)
                .map_err(|InvalidEvent::ZeroPayment| Error::Corrupt("zero payment"))?;
            insert_ledger(&tx, &event)?;
            insert_outbox(&tx, event.id())?;
        }
        tx.execute(
            "INSERT INTO operations (key, request, response) VALUES (?1, ?2, ?3)",
            params![key, request, response],
        )?;
        tx.commit()?;
        Ok(Operation::Recorded(response))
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
        Fact::StockReceived { item, quantity } => (
            "stock_received",
            None,
            Some(item.get()),
            Some(quantity.get()),
            None,
        ),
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
        "stock_received" => Fact::StockReceived {
            item: ItemId::new(from_db(row.item.ok_or(Error::Corrupt("missing item"))?)),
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

    fn all_kinds() -> Vec<Event> {
        let opened = Event::new(
            id(1, 0),
            Fact::Ordered {
                item: ItemId::new(7),
                quantity: qty(2),
            },
        )
        .unwrap();
        let order = opened.order().unwrap();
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
            Event::new(
                id(3, 0),
                Fact::StockReceived {
                    item: ItemId::new(7),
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
        let events = all_kinds();
        for event in &events {
            outbox.record(event).unwrap();
        }
        assert_eq!(outbox.pending().unwrap(), events);
    }

    #[test]
    fn recorded_events_are_still_there_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let events = all_kinds();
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
        let event = all_kinds().remove(0);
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

        assert!(outbox.record(&all_kinds()[0]).is_err());
        crash_tests::assert_consistent(&outbox.conn, 0);
    }

    #[test]
    fn a_sent_event_leaves_pending_but_stays_in_the_ledger() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        let events = all_kinds();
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

    fn ordered_fact(item: u64) -> Fact {
        Fact::Ordered {
            item: ItemId::new(item),
            quantity: qty(1),
        }
    }

    #[test]
    fn a_new_key_stores_the_events_the_key_and_the_response_together() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        let device = DeviceId::new(9);

        let first = outbox
            .record_operation("k1", "item=7", device, |next| {
                assert_eq!(next, 0);
                (vec![ordered_fact(7)], "first".into())
            })
            .unwrap();
        let second = outbox
            .record_operation("k2", "item=8", device, |next| {
                assert_eq!(next, 1, "the next key continues the device's sequence");
                (vec![ordered_fact(8)], "second".into())
            })
            .unwrap();

        assert_eq!(first, Operation::Recorded("first".into()));
        assert_eq!(second, Operation::Recorded("second".into()));
        assert_eq!(outbox.pending().unwrap().len(), 2);
        crash_tests::assert_consistent(&outbox.conn, 2);
    }

    #[test]
    fn the_same_key_and_request_returns_the_stored_response_without_planning() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        let device = DeviceId::new(9);
        outbox
            .record_operation("k", "item=7", device, |_| {
                (vec![ordered_fact(7)], "stored".into())
            })
            .unwrap();

        let again = outbox
            .record_operation("k", "item=7", device, |_| {
                panic!("a repeated key must not plan again")
            })
            .unwrap();

        assert_eq!(again, Operation::Stored("stored".into()));
        assert_eq!(outbox.pending().unwrap().len(), 1);
    }

    #[test]
    fn the_same_key_with_another_request_is_reported_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        let device = DeviceId::new(9);
        outbox
            .record_operation("k", "item=7", device, |_| {
                (vec![ordered_fact(7)], "stored".into())
            })
            .unwrap();

        let other = outbox
            .record_operation("k", "item=8", device, |_| {
                panic!("a reused key must not plan")
            })
            .unwrap();

        assert_eq!(other, Operation::KeyReused);
        assert_eq!(outbox.pending().unwrap().len(), 1);
        crash_tests::assert_consistent(&outbox.conn, 1);
    }

    #[test]
    fn a_response_without_events_is_stored_under_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        let device = DeviceId::new(9);
        outbox
            .record_operation("k", "r", device, |_| (Vec::new(), "refused".into()))
            .unwrap();

        let again = outbox
            .record_operation("k", "r", device, |_| panic!("stored"))
            .unwrap();
        assert_eq!(again, Operation::Stored("refused".into()));
        assert!(outbox.pending().unwrap().is_empty());
    }

    #[test]
    fn a_failure_while_recording_leaves_neither_events_nor_key() {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = open(&dir);
        let device = DeviceId::new(9);
        outbox
            .conn
            .execute_batch(
                "CREATE TEMP TRIGGER refuse_key BEFORE INSERT ON main.operations
                 BEGIN SELECT RAISE(ABORT, 'key refused'); END;",
            )
            .unwrap();

        assert!(
            outbox
                .record_operation("k", "r", device, |_| (vec![ordered_fact(7)], "x".into()))
                .is_err()
        );
        crash_tests::assert_consistent(&outbox.conn, 0);

        outbox
            .conn
            .execute_batch("DROP TRIGGER refuse_key;")
            .unwrap();
        let retried = outbox
            .record_operation("k", "r", device, |next| {
                assert_eq!(next, 0, "the failed attempt used no sequence number");
                (vec![ordered_fact(7)], "x".into())
            })
            .unwrap();
        assert_eq!(retried, Operation::Recorded("x".into()));
    }
}
