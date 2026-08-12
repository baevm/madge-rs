//! JavaScript and TypeScript dependency graph analysis powered by Oxc.

mod graph;

pub use graph::{GraphError, GraphOptions};

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::ast::{CallExpression, Expression, ImportExpression};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_resolver::{
    ResolveError, ResolveOptions, Resolver, TsconfigDiscovery, TsconfigOptions, TsconfigReferences,
};
use oxc_span::SourceType;
use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use walkdir::{DirEntry, WalkDir};

/// The stable, JSON-compatible representation used by Madge reports.
pub type DependencyGraph = BTreeMap<String, Vec<String>>;

/// Source extensions supported by the MVP when no override is supplied.
pub const DEFAULT_EXTENSIONS: &[&str] = &["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts"];

/// Selects the TypeScript configuration used by Oxc's resolver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TsconfigSelection {
    /// Do not use a TypeScript configuration, matching upstream Madge's default.
    Disabled,
    /// Find the nearest `tsconfig.json` for each importing file.
    Auto,
    /// Use one explicit config for the complete analysis.
    File(PathBuf),
}

/// Configuration for dependency analysis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisOptions {
    pub base_dir: Option<PathBuf>,
    pub extensions: Vec<String>,
    pub exclude_patterns: Vec<String>,
    pub tsconfig: TsconfigSelection,
    pub include_npm: bool,
}

impl Default for AnalysisOptions {
    fn default() -> Self {
        Self {
            base_dir: None,
            extensions: DEFAULT_EXTENSIONS.iter().map(ToString::to_string).collect(),
            exclude_patterns: Vec::new(),
            tsconfig: TsconfigSelection::Disabled,
            include_npm: false,
        }
    }
}

/// Category of a non-fatal analysis problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarningKind {
    Parse,
    Resolution,
    DependencyRead,
    UnsupportedTarget,
}

/// A deterministic, structured warning produced during best-effort analysis.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AnalysisWarning {
    pub kind: WarningKind,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub specifier: Option<String>,
    pub message: String,
}

/// Successful graph construction and its non-fatal warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Analysis {
    pub graph: DependencyGraph,
    pub warnings: Vec<AnalysisWarning>,
}

impl Analysis {
    /// Return one deterministic DFS path for each cycle encountered, matching Madge 8.
    #[must_use]
    pub fn circular(&self) -> Vec<Vec<String>> {
        let mut cycles = Vec::new();
        let mut resolved = BTreeSet::new();
        let mut unresolved = Vec::new();
        let mut unresolved_set = BTreeSet::new();

        for id in self.graph.keys() {
            resolve_cycles(
                id,
                &self.graph,
                &mut cycles,
                &mut resolved,
                &mut unresolved,
                &mut unresolved_set,
            );
        }
        cycles
    }

    /// Return modules with a direct edge to `id`.
    #[must_use]
    pub fn dependents(&self, id: &str) -> Vec<String> {
        self.graph
            .iter()
            .filter(|(_, dependencies)| dependencies.iter().any(|dependency| dependency == id))
            .map(|(module, _)| module.clone())
            .collect()
    }

    /// Return graph nodes with no incoming edge.
    #[must_use]
    pub fn orphans(&self) -> Vec<String> {
        let depended_on: BTreeSet<&str> =
            self.graph.values().flatten().map(String::as_str).collect();
        self.graph
            .keys()
            .filter(|module| !depended_on.contains(module.as_str()))
            .cloned()
            .collect()
    }

    /// Return graph nodes with no outgoing edge.
    #[must_use]
    pub fn leaves(&self) -> Vec<String> {
        self.graph
            .iter()
            .filter(|(_, dependencies)| dependencies.is_empty())
            .map(|(module, _)| module.clone())
            .collect()
    }

    /// Return dependency counts sorted by descending count, then module name.
    #[must_use]
    pub fn summary(&self) -> Vec<(String, usize)> {
        let mut summary: Vec<_> = self
            .graph
            .iter()
            .map(|(module, dependencies)| (module.clone(), dependencies.len()))
            .collect();
        summary.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
        summary
    }
}

/// Fatal input or configuration errors.
#[derive(Debug, Error)]
pub enum MadgeError {
    #[error("no input paths supplied")]
    MissingPaths,
    #[error("input path does not exist: {0}")]
    MissingInput(PathBuf),
    #[error("failed to inspect input {path}: {source}")]
    InputIo {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("unsupported source extension for explicit input: {0}")]
    UnsupportedInput(PathBuf),
    #[error("unsupported extension `{0}`; expected one of js, jsx, mjs, cjs, ts, tsx, mts, cts")]
    UnsupportedExtension(String),
    #[error("invalid exclude expression `{pattern}`: {source}")]
    InvalidRegex {
        pattern: String,
        #[source]
        source: regex::Error,
    },
    #[error("base directory does not exist or is not a directory: {0}")]
    InvalidBaseDir(PathBuf),
    #[error("TypeScript config does not exist or is not a file: {0}")]
    InvalidTsconfig(PathBuf),
    #[error("input paths have no common ancestor")]
    NoCommonAncestor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ImportKind {
    Esm,
    CommonJs,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ImportRequest {
    specifier: String,
    kind: ImportKind,
}

/// Analyze the supplied files or directories.
pub fn analyze(paths: &[PathBuf], options: &AnalysisOptions) -> Result<Analysis, MadgeError> {
    if paths.is_empty() {
        return Err(MadgeError::MissingPaths);
    }

    let extensions = validate_extensions(&options.extensions)?;
    let excludes = compile_excludes(&options.exclude_patterns)?;
    let roots = canonicalize_inputs(paths)?;
    let tsconfig = canonicalize_tsconfig(&options.tsconfig)?;

    let base_dir = match &options.base_dir {
        Some(path) => {
            let canonical =
                fs::canonicalize(path).map_err(|_| MadgeError::InvalidBaseDir(path.clone()))?;
            if !canonical.is_dir() {
                return Err(MadgeError::InvalidBaseDir(path.clone()));
            }
            canonical
        }
        None => common_input_directory(&roots).ok_or(MadgeError::NoCommonAncestor)?,
    };

    let discovered: Result<Vec<BTreeSet<PathBuf>>, MadgeError> = roots
        .par_iter()
        .map(|root| discover_root(root, &extensions))
        .collect();
    let mut initial_files = BTreeSet::new();
    for files in discovered? {
        initial_files.extend(files);
    }

    let esm_resolver = build_resolver(&tsconfig, &extensions, ImportKind::Esm);
    let cjs_resolver = build_resolver(&tsconfig, &extensions, ImportKind::CommonJs);
    let mut queue: VecDeque<PathBuf> = initial_files.into_iter().collect();
    let explicit_files: BTreeSet<PathBuf> = roots
        .iter()
        .filter(|path| path.is_file())
        .cloned()
        .collect();
    let mut visited = BTreeSet::new();
    let mut graph_paths: BTreeMap<PathBuf, BTreeSet<PathBuf>> = BTreeMap::new();
    let mut warnings = Vec::new();

    while let Some(file) = queue.pop_front() {
        if !visited.insert(file.clone()) {
            continue;
        }

        let source = match fs::read_to_string(&file) {
            Ok(source) => source,
            Err(source) if explicit_files.contains(&file) => {
                return Err(MadgeError::InputIo { path: file, source });
            }
            Err(error) => {
                warnings.push(warning(
                    WarningKind::DependencyRead,
                    &file,
                    None,
                    error.to_string(),
                    &base_dir,
                ));
                continue;
            }
        };

        graph_paths.entry(file.clone()).or_default();
        let requests = extract_requests(&file, &source, &base_dir, &mut warnings);
        for request in requests {
            let resolver = match request.kind {
                ImportKind::Esm => &esm_resolver,
                ImportKind::CommonJs => &cjs_resolver,
            };
            match resolver.resolve_file(&file, &request.specifier) {
                Ok(resolution) => {
                    let resolved = resolution.full_path();
                    if is_node_modules_path(&resolved) {
                        if options.include_npm {
                            graph_paths
                                .entry(file.clone())
                                .or_default()
                                .insert(resolved);
                        }
                        continue;
                    }
                    if !is_supported_file(&resolved, &extensions) {
                        warnings.push(warning(
                            WarningKind::UnsupportedTarget,
                            &file,
                            Some(request.specifier),
                            format!("resolved to unsupported target {}", resolved.display()),
                            &base_dir,
                        ));
                        continue;
                    }
                    graph_paths
                        .entry(file.clone())
                        .or_default()
                        .insert(resolved.clone());
                    if !visited.contains(&resolved) {
                        queue.push_back(resolved);
                    }
                }
                Err(ResolveError::Builtin { .. }) => {}
                Err(error) => warnings.push(warning(
                    WarningKind::Resolution,
                    &file,
                    Some(request.specifier),
                    error.to_string(),
                    &base_dir,
                )),
            }
        }
    }

    let mut graph = DependencyGraph::new();
    for (module, dependencies) in graph_paths {
        let id = normalized_relative(&base_dir, &module);
        if excludes.iter().any(|exclude| exclude.is_match(&id)) {
            continue;
        }
        let dependencies = dependencies
            .iter()
            .map(|dependency| normalized_relative(&base_dir, dependency))
            .filter(|dependency| !excludes.iter().any(|exclude| exclude.is_match(dependency)))
            .collect();
        graph.insert(id, dependencies);
    }
    warnings.sort();
    warnings.dedup();

    Ok(Analysis { graph, warnings })
}

fn validate_extensions(extensions: &[String]) -> Result<BTreeSet<String>, MadgeError> {
    let extensions = if extensions.is_empty() {
        DEFAULT_EXTENSIONS
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    } else {
        extensions
            .iter()
            .map(|extension| {
                extension
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase()
            })
            .collect()
    };
    for extension in &extensions {
        if !DEFAULT_EXTENSIONS.contains(&extension.as_str()) {
            return Err(MadgeError::UnsupportedExtension(extension.clone()));
        }
    }
    Ok(extensions.into_iter().collect())
}

fn compile_excludes(patterns: &[String]) -> Result<Vec<Regex>, MadgeError> {
    patterns
        .iter()
        .map(|pattern| {
            Regex::new(pattern).map_err(|source| MadgeError::InvalidRegex {
                pattern: pattern.clone(),
                source,
            })
        })
        .collect()
}

fn canonicalize_inputs(paths: &[PathBuf]) -> Result<Vec<PathBuf>, MadgeError> {
    paths
        .iter()
        .map(|path| {
            if !path.exists() {
                return Err(MadgeError::MissingInput(path.clone()));
            }
            fs::canonicalize(path).map_err(|source| MadgeError::InputIo {
                path: path.clone(),
                source,
            })
        })
        .collect()
}

fn canonicalize_tsconfig(selection: &TsconfigSelection) -> Result<TsconfigSelection, MadgeError> {
    match selection {
        TsconfigSelection::Disabled => Ok(TsconfigSelection::Disabled),
        TsconfigSelection::Auto => Ok(TsconfigSelection::Auto),
        TsconfigSelection::File(path) => {
            let path =
                fs::canonicalize(path).map_err(|_| MadgeError::InvalidTsconfig(path.clone()))?;
            if !path.is_file() {
                return Err(MadgeError::InvalidTsconfig(path));
            }
            Ok(TsconfigSelection::File(path))
        }
    }
}

fn common_input_directory(roots: &[PathBuf]) -> Option<PathBuf> {
    let directories: Vec<&Path> = roots
        .iter()
        .map(|root| {
            if root.is_dir() {
                root.as_path()
            } else {
                root.parent().unwrap_or(root)
            }
        })
        .collect();
    let mut common = directories.first()?.to_path_buf();
    for directory in directories.iter().skip(1) {
        while !directory.starts_with(&common) {
            if !common.pop() {
                return None;
            }
        }
    }
    Some(common)
}

fn discover_directory(
    root: &Path,
    extensions: &BTreeSet<String>,
    files: &mut BTreeSet<PathBuf>,
) -> Result<(), MadgeError> {
    let walker = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(should_visit);
    for entry in walker {
        let entry = entry.map_err(|error| MadgeError::InputIo {
            path: error.path().unwrap_or(root).to_path_buf(),
            source: error
                .into_io_error()
                .unwrap_or_else(|| std::io::Error::other("directory walk failed")),
        })?;
        if entry.file_type().is_file() && is_supported_file(entry.path(), extensions) {
            let path = fs::canonicalize(entry.path()).map_err(|source| MadgeError::InputIo {
                path: entry.path().to_path_buf(),
                source,
            })?;
            files.insert(path);
        }
    }
    Ok(())
}

fn discover_root(
    root: &Path,
    extensions: &BTreeSet<String>,
) -> Result<BTreeSet<PathBuf>, MadgeError> {
    let mut files = BTreeSet::new();
    if root.is_file() {
        if !is_supported_file(root, extensions) {
            return Err(MadgeError::UnsupportedInput(root.to_path_buf()));
        }
        files.insert(root.to_path_buf());
    } else {
        discover_directory(root, extensions, &mut files)?;
    }
    Ok(files)
}

fn should_visit(entry: &DirEntry) -> bool {
    entry.depth() == 0 || !matches!(entry.file_name().to_str(), Some(".git" | "node_modules"))
}

fn is_supported_file(path: &Path, extensions: &BTreeSet<String>) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extensions.contains(&extension.to_ascii_lowercase()))
}

fn build_resolver(
    tsconfig: &TsconfigSelection,
    extensions: &BTreeSet<String>,
    kind: ImportKind,
) -> Resolver {
    let extensions: Vec<String> = extensions
        .iter()
        .map(|extension| format!(".{extension}"))
        .collect();
    let condition_names = match kind {
        ImportKind::Esm => vec!["node".into(), "import".into()],
        ImportKind::CommonJs => vec!["node".into(), "require".into()],
    };
    let tsconfig = match tsconfig {
        TsconfigSelection::Disabled => None,
        TsconfigSelection::Auto => Some(TsconfigDiscovery::Auto),
        TsconfigSelection::File(config_file) => Some(TsconfigDiscovery::Manual(TsconfigOptions {
            config_file: config_file.clone(),
            references: TsconfigReferences::Auto,
        })),
    };
    Resolver::new(ResolveOptions {
        extensions,
        extension_alias: vec![
            (
                ".js".into(),
                vec![".ts".into(), ".tsx".into(), ".js".into(), ".jsx".into()],
            ),
            (".mjs".into(), vec![".mts".into(), ".mjs".into()]),
            (".cjs".into(), vec![".cts".into(), ".cjs".into()]),
        ],
        condition_names,
        tsconfig,
        builtin_modules: true,
        ..ResolveOptions::default()
    })
}

fn extract_requests(
    path: &Path,
    source: &str,
    base_dir: &Path,
    warnings: &mut Vec<AnalysisWarning>,
) -> BTreeSet<ImportRequest> {
    let Some(source_type) = SourceType::from_path(path).ok() else {
        return BTreeSet::new();
    };
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type).parse();
    if !parsed.diagnostics.is_empty() {
        warnings.push(warning(
            WarningKind::Parse,
            path,
            None,
            format!("{} parser diagnostic(s)", parsed.diagnostics.len()),
            base_dir,
        ));
    }

    let mut requests = BTreeSet::new();
    for specifier in parsed.module_record.requested_modules.keys() {
        requests.insert(ImportRequest {
            specifier: specifier.to_string(),
            kind: ImportKind::Esm,
        });
    }
    let mut collector = DynamicAndRequireCollector {
        requests: &mut requests,
    };
    collector.visit_program(&parsed.program);
    requests
}

struct DynamicAndRequireCollector<'request> {
    requests: &'request mut BTreeSet<ImportRequest>,
}

impl<'ast> Visit<'ast> for DynamicAndRequireCollector<'_> {
    fn visit_call_expression(&mut self, expression: &CallExpression<'ast>) {
        if expression.callee.is_specific_id("require")
            && expression.arguments.len() == 1
            && let Some(argument) = expression.arguments[0].as_expression()
            && let Some(specifier) = literal_specifier(argument)
        {
            self.requests.insert(ImportRequest {
                specifier,
                kind: ImportKind::CommonJs,
            });
        }
        walk::walk_call_expression(self, expression);
    }

    fn visit_import_expression(&mut self, expression: &ImportExpression<'ast>) {
        if let Some(specifier) = literal_specifier(&expression.source) {
            self.requests.insert(ImportRequest {
                specifier,
                kind: ImportKind::Esm,
            });
        }
        walk::walk_import_expression(self, expression);
    }
}

fn literal_specifier(expression: &Expression<'_>) -> Option<String> {
    match expression {
        Expression::StringLiteral(literal) => Some(literal.value.to_string()),
        Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
            template.quasis.first().map(|quasi| {
                quasi
                    .value
                    .cooked
                    .as_ref()
                    .unwrap_or(&quasi.value.raw)
                    .to_string()
            })
        }
        _ => None,
    }
}

fn warning(
    kind: WarningKind,
    path: &Path,
    specifier: Option<String>,
    message: String,
    base_dir: &Path,
) -> AnalysisWarning {
    AnalysisWarning {
        kind,
        path: normalized_relative(base_dir, path),
        specifier,
        message,
    }
}

fn is_node_modules_path(path: &Path) -> bool {
    path.components()
        .any(|component| component.as_os_str() == "node_modules")
}

fn normalized_relative(base: &Path, target: &Path) -> String {
    let path = relative_path(base, target);
    path.components()
        .filter_map(|component| match component {
            Component::Normal(value) => Some(value.to_string_lossy().into_owned()),
            Component::ParentDir => Some("..".to_string()),
            Component::CurDir => None,
            Component::RootDir => Some(String::new()),
            Component::Prefix(prefix) => Some(prefix.as_os_str().to_string_lossy().into_owned()),
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn relative_path(base: &Path, target: &Path) -> PathBuf {
    let base_components: Vec<_> = base.components().collect();
    let target_components: Vec<_> = target.components().collect();
    let shared = base_components
        .iter()
        .zip(&target_components)
        .take_while(|(left, right)| left == right)
        .count();
    if shared == 0 {
        return target.to_path_buf();
    }
    let mut relative = PathBuf::new();
    for _ in shared..base_components.len() {
        relative.push("..");
    }
    for component in &target_components[shared..] {
        relative.push(component.as_os_str());
    }
    relative
}

fn resolve_cycles(
    id: &str,
    graph: &DependencyGraph,
    cycles: &mut Vec<Vec<String>>,
    resolved: &mut BTreeSet<String>,
    unresolved: &mut Vec<String>,
    unresolved_set: &mut BTreeSet<String>,
) {
    if resolved.contains(id) {
        return;
    }
    unresolved.push(id.to_string());
    unresolved_set.insert(id.to_string());

    if let Some(dependencies) = graph.get(id) {
        for dependency in dependencies {
            if resolved.contains(dependency) {
                continue;
            }
            if unresolved_set.contains(dependency) {
                if let Some(start) = unresolved.iter().position(|module| module == dependency) {
                    cycles.push(unresolved[start..].to_vec());
                }
            } else {
                resolve_cycles(
                    dependency,
                    graph,
                    cycles,
                    resolved,
                    unresolved,
                    unresolved_set,
                );
            }
        }
    }

    resolved.insert(id.to_string());
    unresolved_set.remove(id);
    unresolved.pop();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analysis(graph: &[(&str, &[&str])]) -> Analysis {
        Analysis {
            graph: graph
                .iter()
                .map(|(module, dependencies)| {
                    (
                        (*module).to_string(),
                        dependencies
                            .iter()
                            .map(|dependency| (*dependency).to_string())
                            .collect(),
                    )
                })
                .collect(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn graph_queries_are_deterministic() {
        let result = analysis(&[
            ("a.js", &["b.js", "c.js"]),
            ("b.js", &["c.js"]),
            ("c.js", &[]),
        ]);
        assert_eq!(result.dependents("c.js"), ["a.js", "b.js"]);
        assert_eq!(result.orphans(), ["a.js"]);
        assert_eq!(result.leaves(), ["c.js"]);
        assert_eq!(
            result.summary(),
            [("a.js".into(), 2), ("b.js".into(), 1), ("c.js".into(), 0)]
        );
    }

    #[test]
    fn cycles_match_madge_paths() {
        let result = analysis(&[
            ("a.js", &["b.js"]),
            ("b.js", &["c.js"]),
            ("c.js", &["a.js"]),
        ]);
        assert_eq!(result.circular(), [["a.js", "b.js", "c.js"]]);
    }
}
