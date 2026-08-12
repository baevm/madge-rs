use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use thiserror::Error;

use crate::{Analysis, DependencyGraph};

/// Graphviz appearance and execution settings matching Madge 8 defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphOptions {
    pub layout: String,
    pub rankdir: String,
    pub font_name: String,
    pub font_size: String,
    pub background_color: String,
    pub node_color: String,
    pub node_shape: String,
    pub node_style: String,
    pub no_dependency_color: String,
    pub cyclic_node_color: String,
    pub edge_color: String,
    /// Optional path to the Graphviz `dot` executable.
    pub graphviz_dot: Option<PathBuf>,
    /// Additional or overriding Graphviz graph attributes.
    pub graph_attributes: BTreeMap<String, String>,
    /// Additional or overriding Graphviz node attributes.
    pub node_attributes: BTreeMap<String, String>,
    /// Additional or overriding Graphviz edge attributes.
    pub edge_attributes: BTreeMap<String, String>,
}

impl Default for GraphOptions {
    fn default() -> Self {
        Self {
            layout: "dot".into(),
            rankdir: "LR".into(),
            font_name: "Arial".into(),
            font_size: "14px".into(),
            background_color: "#111111".into(),
            node_color: "#c6c5fe".into(),
            node_shape: "box".into(),
            node_style: "rounded".into(),
            no_dependency_color: "#cfffac".into(),
            cyclic_node_color: "#ff6c60".into(),
            edge_color: "#757575".into(),
            graphviz_dot: None,
            graph_attributes: BTreeMap::new(),
            node_attributes: BTreeMap::new(),
            edge_attributes: BTreeMap::new(),
        }
    }
}

impl GraphOptions {
    /// Apply the same monochrome palette as Madge's `--no-color` option.
    #[must_use]
    pub fn without_color(mut self) -> Self {
        self.background_color = "#ffffff".into();
        self.node_color = "#000000".into();
        self.no_dependency_color = "#000000".into();
        self.cyclic_node_color = "#000000".into();
        self.edge_color = "#757575".into();
        self
    }
}

/// Graphviz execution and output errors.
#[derive(Debug, Error)]
pub enum GraphError {
    #[error("Graphviz could not be found. Ensure that `dot` is in your PATH")]
    GraphvizNotFound,
    #[error("failed to execute Graphviz `{command}`: {source}")]
    Execute {
        command: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Graphviz failed with status {status}: {message}")]
    Failed { status: String, message: String },
    #[error("Graphviz returned non-UTF-8 DOT output: {0}")]
    InvalidDot(#[from] std::string::FromUtf8Error),
    #[error("failed to write image {path}: {source}")]
    WriteImage {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl Analysis {
    /// Return Graphviz-laid-out DOT output.
    pub fn dot(&self, circular_only: bool, options: &GraphOptions) -> Result<String, GraphError> {
        String::from_utf8(self.render_graph("dot", circular_only, options)?)
            .map_err(GraphError::from)
    }

    /// Return an SVG document as bytes.
    pub fn svg(&self, circular_only: bool, options: &GraphOptions) -> Result<Vec<u8>, GraphError> {
        self.render_graph("svg", circular_only, options)
    }

    /// Render an image, selecting its Graphviz format from the file extension.
    /// Files without an extension are rendered as PNG, matching Madge.
    pub fn image(
        &self,
        image_path: impl AsRef<Path>,
        circular_only: bool,
        options: &GraphOptions,
    ) -> Result<PathBuf, GraphError> {
        let image_path = image_path.as_ref();
        let format = image_path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("png");
        let image = self.render_graph(format, circular_only, options)?;
        fs::write(image_path, image).map_err(|source| GraphError::WriteImage {
            path: image_path.to_path_buf(),
            source,
        })?;
        image_path
            .canonicalize()
            .map_err(|source| GraphError::WriteImage {
                path: image_path.to_path_buf(),
                source,
            })
    }

    fn render_graph(
        &self,
        format: &str,
        circular_only: bool,
        options: &GraphOptions,
    ) -> Result<Vec<u8>, GraphError> {
        let cycles = self.circular();
        let graph = if circular_only {
            circular_graph(&self.graph, &cycles)
        } else {
            self.graph.clone()
        };
        let attributes = Attributes::new(options);
        let source = create_dot_source(&graph, &cycles, options, &attributes);
        run_graphviz(&source, format, options, &attributes)
    }
}

struct Attributes {
    graph: Vec<(String, String)>,
    node: Vec<(String, String)>,
    edge: Vec<(String, String)>,
}

impl Attributes {
    fn new(options: &GraphOptions) -> Self {
        let mut graph = vec![
            ("overlap".into(), "false".into()),
            ("pad".into(), "0.3".into()),
            ("rankdir".into(), options.rankdir.clone()),
            ("layout".into(), options.layout.clone()),
            ("bgcolor".into(), options.background_color.clone()),
        ];
        let mut edge = vec![("color".into(), options.edge_color.clone())];
        let mut node = vec![
            ("fontname".into(), options.font_name.clone()),
            ("fontsize".into(), options.font_size.clone()),
            ("color".into(), options.node_color.clone()),
            ("shape".into(), options.node_shape.clone()),
            ("style".into(), options.node_style.clone()),
            ("height".into(), "0".into()),
            ("fontcolor".into(), options.node_color.clone()),
        ];
        merge_attributes(&mut graph, &options.graph_attributes);
        merge_attributes(&mut node, &options.node_attributes);
        merge_attributes(&mut edge, &options.edge_attributes);
        Self { graph, node, edge }
    }
}

fn merge_attributes(target: &mut Vec<(String, String)>, overrides: &BTreeMap<String, String>) {
    for (key, value) in overrides {
        if let Some((_, current)) = target.iter_mut().find(|(current, _)| current == key) {
            current.clone_from(value);
        } else {
            target.push((key.clone(), value.clone()));
        }
    }
}

fn circular_graph(graph: &DependencyGraph, cycles: &[Vec<String>]) -> DependencyGraph {
    let cyclic: BTreeSet<&str> = cycles.iter().flatten().map(String::as_str).collect();
    graph
        .iter()
        .filter(|(module, _)| cyclic.contains(module.as_str()))
        .map(|(module, dependencies)| {
            (
                module.clone(),
                dependencies
                    .iter()
                    .filter(|dependency| cyclic.contains(dependency.as_str()))
                    .cloned()
                    .collect(),
            )
        })
        .collect()
}

fn create_dot_source(
    graph: &DependencyGraph,
    cycles: &[Vec<String>],
    options: &GraphOptions,
    attributes: &Attributes,
) -> String {
    let cyclic: BTreeSet<&str> = cycles.iter().flatten().map(String::as_str).collect();
    let mut node_order = Vec::new();
    let mut seen = BTreeSet::new();
    let mut node_colors: BTreeMap<String, String> = BTreeMap::new();
    let mut edges = Vec::new();

    for (module, dependencies) in graph {
        add_node(module, &mut seen, &mut node_order);
        if dependencies.is_empty() {
            node_colors.insert(module.clone(), options.no_dependency_color.clone());
        } else if cyclic.contains(module.as_str()) {
            node_colors.insert(module.clone(), options.cyclic_node_color.clone());
        }
        for dependency in dependencies {
            add_node(dependency, &mut seen, &mut node_order);
            if !graph.contains_key(dependency) {
                node_colors.insert(dependency.clone(), options.no_dependency_color.clone());
            }
            edges.push((module, dependency));
        }
    }

    let mut output = String::from("digraph \"G\" {\n");
    write_attribute_block(&mut output, "graph", &attributes.graph);
    write_attribute_block(&mut output, "edge", &attributes.edge);
    write_attribute_block(&mut output, "node", &attributes.node);
    for node in node_order {
        let quoted = quote_dot(&node);
        if let Some(color) = node_colors.get(&node) {
            output.push_str(&format!(
                "  {quoted} [\n    color = {};\n    fontcolor = {};\n  ];\n",
                quote_dot(color),
                quote_dot(color)
            ));
        } else {
            output.push_str(&format!("  {quoted};\n"));
        }
    }
    for (from, to) in edges {
        output.push_str(&format!("  {} -> {};\n", quote_dot(from), quote_dot(to)));
    }
    output.push_str("}\n");
    output
}

fn add_node(node: &str, seen: &mut BTreeSet<String>, order: &mut Vec<String>) {
    if seen.insert(node.to_string()) {
        order.push(node.to_string());
    }
}

fn write_attribute_block(output: &mut String, name: &str, attributes: &[(String, String)]) {
    output.push_str(&format!("  {name} [\n"));
    for (key, value) in attributes {
        output.push_str(&format!("    {key} = {};\n", quote_dot(value)));
    }
    output.push_str("  ];\n");
}

fn quote_dot(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

fn run_graphviz(
    source: &str,
    format: &str,
    options: &GraphOptions,
    attributes: &Attributes,
) -> Result<Vec<u8>, GraphError> {
    let command = options
        .graphviz_dot
        .clone()
        .unwrap_or_else(|| PathBuf::from("dot"));
    let mut process = Command::new(&command);
    process
        .arg("-q")
        .arg(format!("-T{format}"))
        .args(command_attributes("G", &attributes.graph))
        .args(command_attributes("N", &attributes.node))
        .args(command_attributes("E", &attributes.edge))
        .arg(format!("-K{}", options.layout))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = process.spawn().map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            GraphError::GraphvizNotFound
        } else {
            GraphError::Execute {
                command: command.clone(),
                source,
            }
        }
    })?;
    child
        .stdin
        .take()
        .expect("piped Graphviz stdin must exist")
        .write_all(source.as_bytes())
        .map_err(|source| GraphError::Execute {
            command: command.clone(),
            source,
        })?;
    let output = child
        .wait_with_output()
        .map_err(|source| GraphError::Execute { command, source })?;
    if !output.status.success() {
        return Err(GraphError::Failed {
            status: output.status.to_string(),
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(output.stdout)
}

fn command_attributes<'a>(
    category: &'a str,
    attributes: &'a [(String, String)],
) -> impl Iterator<Item = String> + 'a {
    attributes
        .iter()
        .map(move |(key, value)| format!("-{category}{key}={value}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circular_graph_matches_madge_filtering() {
        let graph = BTreeMap::from([
            ("a.js".into(), vec!["b.js".into(), "leaf.js".into()]),
            ("b.js".into(), vec!["a.js".into()]),
            ("leaf.js".into(), vec![]),
        ]);
        assert_eq!(
            circular_graph(&graph, &[vec!["a.js".into(), "b.js".into()]]),
            BTreeMap::from([
                ("a.js".into(), vec!["b.js".into()]),
                ("b.js".into(), vec!["a.js".into()]),
            ])
        );
    }

    #[test]
    fn quotes_dot_identifiers() {
        assert_eq!(quote_dot("a\\b\"c\n"), "\"a\\\\b\\\"c\\n\"");
    }
}
