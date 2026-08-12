use std::path::PathBuf;
use std::process::Command;

fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(path)
}

fn madge() -> Command {
    Command::new(env!("CARGO_BIN_EXE_madge"))
}

#[test]
fn prints_compatible_json_graph() {
    let output = madge()
        .args(["--json", fixture("circular/a.js").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let graph: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(graph["a.js"], serde_json::json!(["b.js"]));
    assert_eq!(graph["c.js"], serde_json::json!(["a.js"]));
}

#[test]
fn circular_report_uses_exit_one() {
    let output = madge()
        .args([
            "--circular",
            "--json",
            fixture("circular/a.js").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        serde_json::json!([["a.js", "b.js", "c.js"]])
    );
    assert!(output.stderr.is_empty());
}

#[test]
fn warning_details_stay_on_stderr_and_json_stays_clean() {
    let output = madge()
        .args([
            "--json",
            "--warning",
            fixture("modern/unresolved.js").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap();
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("warning[resolution]")
    );
}

#[test]
fn reports_are_mutually_exclusive() {
    let output = madge()
        .args([
            "--summary",
            "--leaves",
            fixture("modern/entry.ts").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("cannot be used with")
    );
}
