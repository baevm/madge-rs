use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use madge_rs::{AnalysisOptions, TsconfigSelection, WarningKind, analyze};

fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(path)
}

#[test]
fn analyzes_modern_esm_dynamic_and_commonjs_syntax() {
    let root = fixture("modern");
    let result = analyze(&[root.join("entry.ts")], &AnalysisOptions::default()).unwrap();

    assert_eq!(
        result.graph,
        BTreeMap::from([
            ("common.cjs".into(), vec!["leaf.mjs".into()]),
            ("dynamic.tsx".into(), vec![]),
            (
                "entry.ts".into(),
                vec![
                    "common.cjs".into(),
                    "dynamic.tsx".into(),
                    "reexport.ts".into(),
                    "template.js".into(),
                    "types.ts".into(),
                ]
            ),
            ("leaf.mjs".into(), vec![]),
            ("reexport.ts".into(), vec![]),
            ("template.js".into(), vec![]),
            ("types.ts".into(), vec![]),
        ])
    );
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
}

#[test]
fn discovers_directories_and_applies_excludes() {
    let root = fixture("modern");
    let options = AnalysisOptions {
        exclude_patterns: vec!["^(broken|unresolved)\\.js$".into()],
        ..AnalysisOptions::default()
    };
    let result = analyze(&[root], &options).unwrap();
    assert!(!result.graph.contains_key("broken.js"));
    assert!(!result.graph.contains_key("unresolved.js"));
    assert!(result.graph.contains_key("entry.ts"));
}

#[test]
fn reports_parse_and_resolution_warnings_without_failing() {
    let root = fixture("modern");
    let result = analyze(
        &[root.join("broken.js"), root.join("unresolved.js")],
        &AnalysisOptions::default(),
    )
    .unwrap();
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.kind == WarningKind::Parse)
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.kind == WarningKind::Resolution)
    );
    assert_eq!(result.graph["broken.js"], ["template.js"]);
}

#[test]
fn auto_discovers_tsconfig_paths() {
    let root = fixture("aliases");
    let options = AnalysisOptions {
        tsconfig: TsconfigSelection::Auto,
        ..AnalysisOptions::default()
    };
    let result = analyze(&[root.join("index.ts")], &options).unwrap();
    assert_eq!(result.graph["index.ts"], ["lib/aliased.ts"]);
}

#[test]
fn does_not_discover_tsconfig_by_default() {
    let root = fixture("aliases");
    let result = analyze(&[root.join("index.ts")], &AnalysisOptions::default()).unwrap();
    assert!(result.graph["index.ts"].is_empty());
    assert_eq!(result.warnings.len(), 1);
    assert_eq!(result.warnings[0].kind, WarningKind::Resolution);
}

#[test]
fn explicit_tsconfig_paths_work() {
    let root = fixture("aliases");
    let options = AnalysisOptions {
        tsconfig: TsconfigSelection::File(root.join("tsconfig.json")),
        ..AnalysisOptions::default()
    };
    let result = analyze(&[root.join("index.ts")], &options).unwrap();
    assert_eq!(result.graph["index.ts"], ["lib/aliased.ts"]);
}

#[test]
fn relative_explicit_tsconfig_paths_work() {
    let options = AnalysisOptions {
        tsconfig: TsconfigSelection::File(PathBuf::from("tests/fixtures/aliases/tsconfig.json")),
        ..AnalysisOptions::default()
    };
    let result = analyze(&[fixture("aliases/index.ts")], &options).unwrap();
    assert_eq!(result.graph["index.ts"], ["lib/aliased.ts"]);
}

#[test]
fn filters_discovery_extensions() {
    let root = fixture("modern");
    let options = AnalysisOptions {
        extensions: vec!["js".into()],
        ..AnalysisOptions::default()
    };
    let result = analyze(&[root], &options).unwrap();
    assert_eq!(
        result.graph.keys().cloned().collect::<Vec<_>>(),
        ["broken.js", "template.js", "unresolved.js"]
    );
}

#[test]
fn follows_dependencies_outside_the_display_base() {
    let temp = tempfile::tempdir().unwrap();
    let app = temp.path().join("app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("entry.js"), "import '../shared.js';").unwrap();
    fs::write(temp.path().join("shared.js"), "export const shared = true;").unwrap();

    let result = analyze(&[app.join("entry.js")], &AnalysisOptions::default()).unwrap();
    assert_eq!(result.graph["entry.js"], ["../shared.js"]);
    assert_eq!(result.graph["../shared.js"], Vec::<String>::new());
}

#[test]
fn package_exports_use_import_and_require_conditions_and_stay_shallow() {
    let temp = tempfile::tempdir().unwrap();
    let package = temp.path().join("node_modules/pkg");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"exports":{"import":"./esm.js","require":"./cjs.cjs"}}"#,
    )
    .unwrap();
    fs::write(package.join("esm.js"), "export default true;").unwrap();
    fs::write(package.join("cjs.cjs"), "module.exports = true;").unwrap();
    fs::write(
        temp.path().join("entry.js"),
        "import 'pkg'; require('pkg');",
    )
    .unwrap();

    let excluded = analyze(&[temp.path().join("entry.js")], &AnalysisOptions::default()).unwrap();
    assert!(excluded.graph["entry.js"].is_empty());

    let included = analyze(
        &[temp.path().join("entry.js")],
        &AnalysisOptions {
            include_npm: true,
            ..AnalysisOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        included.graph["entry.js"],
        ["node_modules/pkg/cjs.cjs", "node_modules/pkg/esm.js"]
    );
    assert!(!included.graph.contains_key("node_modules/pkg/cjs.cjs"));
    assert!(!included.graph.contains_key("node_modules/pkg/esm.js"));
}
