//! Kills a real process while it is inside a SQLite transaction.
//!
//! The parent test re-runs this test binary to execute one `#[ignore]`d child test,
//! waits for the child to report that it is between two statements, and sends
//! SIGKILL. A temporary trigger on the child's connection pauses it between the
//! ledger insert and the outbox insert of the real `Outbox::record`.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

use ledger_core::{DeviceId, Event, EventId, Fact, ItemId, Quantity};
use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;

use crate::{Outbox, insert_ledger};

const DB_VAR: &str = "OUTBOX_CRASH_DB";
const CHILD_PAUSE_IN_RECORD: &str = "crash_tests::child_pause_in_record";
const CHILD_PAUSE_BEFORE_COMMIT: &str = "crash_tests::child_pause_before_commit";
const CHILD_NON_ATOMIC: &str = "crash_tests::child_non_atomic";

fn event(sequence: u64) -> Event {
    Event::new(
        EventId::new(DeviceId::new(1), sequence),
        Fact::Ordered {
            item: ItemId::new(7),
            quantity: Quantity::new(1).unwrap(),
        },
    )
    .unwrap()
}

/// Ledger rows and outbox rows must pair up one to one, and `expected` of each must exist.
pub(crate) fn assert_consistent(conn: &Connection, expected: usize) {
    let count = |sql: &str| {
        let n: i64 = conn.query_row(sql, [], |r| r.get(0)).unwrap();
        usize::try_from(n).unwrap()
    };
    let ledger = count("SELECT count(*) FROM ledger");
    let outbox = count("SELECT count(*) FROM outbox");
    let ledger_without_outbox = count(
        "SELECT count(*) FROM ledger l
         WHERE NOT EXISTS (SELECT 1 FROM outbox o WHERE o.device = l.device AND o.sequence = l.sequence)",
    );
    let outbox_without_ledger = count(
        "SELECT count(*) FROM outbox o
         WHERE NOT EXISTS (SELECT 1 FROM ledger l WHERE o.device = l.device AND o.sequence = l.sequence)",
    );
    assert_eq!(ledger_without_outbox, 0, "mutation without its event");
    assert_eq!(outbox_without_ledger, 0, "event without its mutation");
    assert_eq!((ledger, outbox), (expected, expected));
}

/// Runs `child` in a new process, waits until it prints MIDWAY, then kills it.
fn kill_child_midway(child: &str, db: &std::path::Path) {
    let mut process = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", child, "--nocapture"])
        .env(DB_VAR, db)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = process.stdout.take().unwrap();
    let reached = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .any(|line| line == "MIDWAY");
    process.kill().unwrap();
    process.wait().unwrap();
    assert!(
        reached,
        "child {child} exited without reaching its pause point"
    );
}

fn child_db() -> std::path::PathBuf {
    std::env::var_os(DB_VAR)
        .expect("child tests are started by the parent tests")
        .into()
}

fn pause_forever() -> rusqlite::Result<i64> {
    println!("MIDWAY");
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

fn install_pause(outbox: &Outbox, trigger_on: &str) {
    outbox
        .conn
        .create_scalar_function("pause_here", 0, FunctionFlags::SQLITE_UTF8, |_| {
            pause_forever()
        })
        .unwrap();
    outbox
        .conn
        .execute_batch(&format!(
            "CREATE TEMP TRIGGER pause AFTER INSERT ON main.{trigger_on}
             BEGIN SELECT pause_here(); END;"
        ))
        .unwrap();
}

#[test]
#[ignore = "runs as a child process of the kill tests"]
fn child_pause_in_record() {
    let mut outbox = Outbox::open(&child_db()).unwrap();
    outbox.record(&event(0)).unwrap();
    install_pause(&outbox, "ledger");
    outbox.record(&event(1)).unwrap();
}

#[test]
#[ignore = "runs as a child process of the kill tests"]
fn child_pause_before_commit() {
    let mut outbox = Outbox::open(&child_db()).unwrap();
    outbox.record(&event(0)).unwrap();
    install_pause(&outbox, "outbox");
    outbox.record(&event(1)).unwrap();
}

#[test]
#[ignore = "runs as a child process of the kill tests"]
fn child_non_atomic() {
    let outbox = Outbox::open(&child_db()).unwrap();
    insert_ledger(&outbox.conn, &event(0)).unwrap();
    println!("MIDWAY");
    pause_forever().unwrap();
}

#[test]
fn killed_between_the_ledger_insert_and_the_outbox_insert_leaves_neither() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ledger.db");
    kill_child_midway(CHILD_PAUSE_IN_RECORD, &db);

    let outbox = Outbox::open(&db).unwrap();
    assert_consistent(&outbox.conn, 1);
    assert_eq!(outbox.pending().unwrap(), vec![event(0)]);
}

#[test]
fn killed_after_both_inserts_but_before_commit_leaves_neither() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ledger.db");
    kill_child_midway(CHILD_PAUSE_BEFORE_COMMIT, &db);

    let outbox = Outbox::open(&db).unwrap();
    assert_consistent(&outbox.conn, 1);
    assert_eq!(outbox.pending().unwrap(), vec![event(0)]);
}

/// Control: the same kill against two separate autocommit statements must be
/// caught by `assert_consistent`, otherwise the checks above prove nothing.
#[test]
fn the_check_detects_a_writer_that_is_not_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ledger.db");
    kill_child_midway(CHILD_NON_ATOMIC, &db);

    let outbox = Outbox::open(&db).unwrap();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_consistent(&outbox.conn, 1);
    }));
    assert!(
        outcome.is_err(),
        "a ledger row without its outbox row went unnoticed"
    );
}
