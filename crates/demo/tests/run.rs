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
