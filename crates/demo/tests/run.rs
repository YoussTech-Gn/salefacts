use std::process::Command;

fn run(seed: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_demo"))
        .arg(seed)
        .output()
        .expect("the demo starts");
    assert!(
        output.status.success(),
        "the demo failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("the demo prints text")
}

#[test]
fn the_same_seed_prints_the_same_run() {
    assert_eq!(run("7"), run("7"));
}

#[test]
fn both_sales_are_kept_and_flagged_and_nothing_is_promised() {
    let text = run("7");

    assert_eq!(text.matches("\"atRisk\": true").count(), 2);
    assert_eq!(text.matches("\"state\": \"paid\"").count(), 2);
    assert_eq!(text.matches("\"state\": \"pending\"").count(), 2);
    assert_eq!(text.matches("\"state\": \"not_reserved\"").count(), 2);
    assert!(!text.contains("\"state\": \"reserved\""));
    assert!(!text.contains("\"state\": \"handed_over\""));
    assert!(text.contains("\"isPromise\": false"));
}

#[test]
fn every_seed_reaches_the_same_outcome() {
    for seed in ["1", "2", "99", "123456"] {
        let text = run(seed);
        assert_eq!(text.matches("\"atRisk\": true").count(), 2, "seed {seed}");
    }
}

#[test]
fn a_seed_that_is_not_a_number_is_refused_with_a_message() {
    let output = Command::new(env!("CARGO_BIN_EXE_demo"))
        .arg("seven")
        .output()
        .expect("the demo starts");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage: demo [seed]"));
}

#[test]
fn a_kept_ledger_is_served_with_both_orders_at_risk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kept.db");
    let output = Command::new(env!("CARGO_BIN_EXE_demo"))
        .args(["7", "--keep-ledger"])
        .arg(&path)
        .output()
        .expect("the demo starts");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Serve it with: cargo run -p server --"));

    // The kept file is the same ledger the server reads, not a copy of the output.
    let snapshot = server::load_snapshot(&path).unwrap();
    assert_eq!(snapshot.orders.len(), 2);
    assert_eq!(snapshot.stock.at_risk(&snapshot.orders).len(), 2);
}

#[test]
fn an_existing_ledger_file_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("merchant.db");
    std::fs::write(&path, b"not the demo's").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_demo"))
        .arg("--keep-ledger")
        .arg(&path)
        .output()
        .expect("the demo starts");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("already exists"));
    assert_eq!(std::fs::read(&path).unwrap(), b"not the demo's");
}
