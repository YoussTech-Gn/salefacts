//! Kills a process that is recording events as fast as it can, at varied moments.
//!
//! Complements the deterministic mid-transaction kills in `src/crash_tests.rs`:
//! here the kill lands wherever the OS scheduler puts it, using only the public API.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use ledger_core::{DeviceId, Event, EventId, Fact, ItemId, Quantity};
use outbox::Outbox;

const DB_VAR: &str = "OUTBOX_KILL_DB";
const CHILD: &str = "child_records_until_killed";
const ROUNDS: u64 = 25;

fn event(sequence: u64) -> Event {
    Event::new(
        EventId::new(DeviceId::new(1), sequence),
        Fact::Ordered {
            item: ItemId::new(sequence),
            quantity: Quantity::new(1).unwrap(),
        },
    )
    .unwrap()
}

#[test]
#[ignore = "runs as a child process of the kill test"]
fn child_records_until_killed() {
    let path = std::env::var_os(DB_VAR).expect("started by the kill test");
    let mut outbox = Outbox::open(Path::new(&path)).unwrap();
    let mut sequence = 0u64;
    loop {
        outbox.record(&event(sequence)).unwrap();
        println!("ACKED {sequence}");
        sequence += 1;
    }
}

fn next(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

#[test]
fn a_process_killed_mid_write_never_leaves_half_an_event() {
    let dir = tempfile::tempdir().unwrap();
    for round in 0..ROUNDS {
        let seed = round + 1;
        let mut rng = seed;
        let acked_before_kill = 1 + next(&mut rng) % 40;
        let extra_delay = Duration::from_micros(next(&mut rng) % 3_000);
        let db = dir.path().join(format!("round-{round}.db"));

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", CHILD, "--nocapture"])
            .env(DB_VAR, &db)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut acked = 0u64;
        // The reader stays open until the child is dead: closing the pipe first
        // would make the child's next println panic and stop it cleanly.
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        for line in (&mut reader).lines() {
            if line.unwrap().starts_with("ACKED") {
                acked += 1;
                if acked == acked_before_kill {
                    break;
                }
            }
        }
        std::thread::sleep(extra_delay);
        child.kill().unwrap();
        let status = child.wait().unwrap();
        drop(reader);
        assert!(!status.success(), "child exited by itself, not by the kill");

        let context = format!("seed={seed} round={round} acked_seen={acked}");
        assert_eq!(acked, acked_before_kill, "child stopped early: {context}");

        let raw = rusqlite::Connection::open(&db).unwrap();
        let count = |sql: &str| -> i64 { raw.query_row(sql, [], |r| r.get(0)).unwrap() };
        let ledger = count("SELECT count(*) FROM ledger");
        let outbox_rows = count("SELECT count(*) FROM outbox");
        let orphans = count(
            "SELECT count(*) FROM ledger l FULL OUTER JOIN outbox o
               ON o.device = l.device AND o.sequence = l.sequence
             WHERE l.device IS NULL OR o.device IS NULL",
        );
        assert_eq!(orphans, 0, "half an event: {context}");
        assert_eq!(ledger, outbox_rows, "counts differ: {context}");
        assert!(
            ledger >= i64::try_from(acked).unwrap(),
            "acknowledged event lost: ledger={ledger} {context}"
        );
        let highest = count("SELECT max(sequence) FROM ledger");
        assert_eq!(highest + 1, ledger, "gap in recorded sequence: {context}");

        let pending = Outbox::open(&db).unwrap().pending().unwrap();
        assert_eq!(
            i64::try_from(pending.len()).unwrap(),
            ledger,
            "pending disagrees with ledger: {context}"
        );
    }
}
