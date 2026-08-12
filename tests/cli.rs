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

#[test]
fn circular_dot_renders_only_cycles_and_exits_successfully() {
    if Command::new("dot").arg("-V").output().is_err() {
        return;
    }
    let output = madge()
        .args([
            "--circular",
            "--dot",
            fixture("circular/a.js").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let dot = String::from_utf8(output.stdout).unwrap();
    assert!(dot.contains("color=\"#ff6c60\""));
    assert!(dot.contains("\"a.js\" -> \"b.js\""));
}

#[test]
fn image_writes_the_requested_format() {
    if Command::new("dot").arg("-V").output().is_err() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let image = temp.path().join("graph.svg");
    let output = madge()
        .args([
            "--image",
            image.to_str().unwrap(),
            fixture("circular/a.js").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("Image created at")
    );
    assert!(std::fs::read_to_string(image).unwrap().contains("<svg"));
}

#[test]
fn colors_human_readable_output_when_forced() {
    let output = madge()
        .env("FORCE_COLOR", "1")
        .env_remove("NO_COLOR")
        .arg(fixture("circular/a.js"))
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("\x1b[36m\x1b[1ma.js\x1b[22m\x1b[39m"));
    assert!(stdout.contains("\x1b[90m  b.js\x1b[39m"));
}

#[test]
fn no_color_overrides_a_forced_color_environment() {
    let output = madge()
        .env("FORCE_COLOR", "1")
        .env_remove("NO_COLOR")
        .args(["--no-color", fixture("circular/a.js").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(!output.stdout.contains(&0x1b));
    assert!(!output.stderr.contains(&0x1b));
}

#[test]
fn json_remains_uncolored_when_color_is_forced() {
    let output = madge()
        .env("FORCE_COLOR", "1")
        .env_remove("NO_COLOR")
        .args(["--json", fixture("circular/a.js").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(!output.stdout.contains(&0x1b));
    serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap();
}

#[test]
fn colors_warning_details_on_stderr() {
    let output = madge()
        .env("FORCE_COLOR", "1")
        .env_remove("NO_COLOR")
        .args([
            "--warning",
            fixture("modern/unresolved.js").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("\x1b[33m\x1b[1mwarning[resolution]:\x1b[22m\x1b[39m"));
}

#[test]
fn no_color_uses_the_upstream_monochrome_graph_palette() {
    if Command::new("dot").arg("-V").output().is_err() {
        return;
    }
    let output = madge()
        .env("FORCE_COLOR", "1")
        .env_remove("NO_COLOR")
        .args([
            "--no-color",
            "--dot",
            fixture("circular/a.js").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(!output.stdout.contains(&0x1b));
    let dot = String::from_utf8(output.stdout).unwrap();
    assert!(dot.contains("bgcolor=white") || dot.contains("bgcolor=\"#ffffff\""));
    assert!(!dot.contains("#ff6c60"));
}

#[test]
fn prints_processing_summary_before_human_reports() {
    let output = madge().arg(fixture("circular/a.js")).output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut lines = stdout.lines();
    let summary = lines.next().unwrap();
    assert!(summary.starts_with("Processed 3 files ("), "{summary}");
    assert!(summary.ends_with(") "));
    assert_eq!(lines.next(), Some(""));
    assert_eq!(lines.next(), Some("a.js"));
}

#[test]
fn processing_summary_includes_warning_count() {
    let output = madge()
        .arg(fixture("modern/unresolved.js"))
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let summary = stdout.lines().next().unwrap();
    assert!(summary.starts_with("Processed 1 file ("), "{summary}");
    assert!(summary.ends_with(" (1 warning)"), "{summary}");
}

#[test]
fn processing_summary_uses_upstream_ansi_styles() {
    let output = madge()
        .env("FORCE_COLOR", "1")
        .env_remove("NO_COLOR")
        .arg(fixture("modern/unresolved.js"))
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let summary = stdout.lines().next().unwrap();
    assert!(summary.contains("Processed \x1b[1m1\x1b[22m file \x1b[2m("));
    assert!(summary.contains("(\x1b[33m\x1b[1m1 warning\x1b[22m\x1b[39m)"));
}

#[test]
fn processing_summary_is_omitted_for_dot() {
    if Command::new("dot").arg("-V").output().is_err() {
        return;
    }
    let output = madge()
        .args(["--dot", fixture("circular/a.js").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.starts_with("digraph G {"));
    assert!(!stdout.contains("Processed"));
}
