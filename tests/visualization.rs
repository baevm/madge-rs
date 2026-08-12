use std::path::PathBuf;
use std::process::Command;

use madge_rs::{AnalysisOptions, GraphError, GraphOptions, analyze};

fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(path)
}

fn graphviz_available() -> bool {
    Command::new("dot")
        .arg("-V")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn dot_uses_madge_defaults_and_circular_colors() {
    if !graphviz_available() {
        return;
    }
    let result = analyze(&[fixture("circular/a.js")], &AnalysisOptions::default()).unwrap();
    let dot = result.dot(true, &GraphOptions::default()).unwrap();

    assert!(dot.starts_with("digraph G {"));
    assert!(dot.contains("bgcolor=\"#111111\""));
    assert!(dot.contains("rankdir=LR"));
    assert!(dot.contains("fontname=Arial"));
    assert!(dot.contains("color=\"#ff6c60\""));
    assert!(dot.contains("\"a.js\" -> \"b.js\""));
    assert!(!dot.contains("#cfffac"));
}

#[test]
fn monochrome_dot_matches_madge_palette() {
    if !graphviz_available() {
        return;
    }
    let result = analyze(&[fixture("circular/a.js")], &AnalysisOptions::default()).unwrap();
    let dot = result
        .dot(false, &GraphOptions::default().without_color())
        .unwrap();
    assert!(dot.contains("bgcolor=white") || dot.contains("bgcolor=\"#ffffff\""));
    assert!(dot.contains("color=black") || dot.contains("color=\"#000000\""));
    assert!(!dot.contains("#ff6c60"));
}

#[test]
fn writes_svg_images() {
    if !graphviz_available() {
        return;
    }
    let result = analyze(&[fixture("circular/a.js")], &AnalysisOptions::default()).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("graph.svg");
    let written = result
        .image(&destination, false, &GraphOptions::default())
        .unwrap();
    assert_eq!(written, destination.canonicalize().unwrap());
    let svg = std::fs::read_to_string(destination).unwrap();
    assert!(svg.contains("<svg"));
    assert!(svg.contains("#111111"));
}

#[test]
fn reports_a_missing_graphviz_executable() {
    let result = analyze(&[fixture("circular/a.js")], &AnalysisOptions::default()).unwrap();
    let options = GraphOptions {
        graphviz_dot: Some(PathBuf::from("definitely-not-a-graphviz-executable")),
        ..GraphOptions::default()
    };
    assert!(matches!(
        result.dot(false, &options),
        Err(GraphError::GraphvizNotFound)
    ));
}
