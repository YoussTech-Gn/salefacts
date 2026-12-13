use rusqlite::Connection;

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
