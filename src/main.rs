use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{ArgAction, ArgGroup, Parser};
use madge_rs::{Analysis, AnalysisOptions, GraphOptions, TsconfigSelection, WarningKind, analyze};
use serde::Serialize;

#[derive(Debug, Parser)]
#[command(
    name = "madge",
    version,
    about = "Create dependency graphs from JavaScript and TypeScript modules",
    override_usage = "madge [OPTIONS] <SRC>...",
    group = ArgGroup::new("report")
        .args(["summary", "circular", "depends", "orphans", "leaves"])
        .multiple(false)
)]
struct Cli {
    /// Source files or directories to analyze
    #[arg(value_name = "SRC", required = true)]
    paths: Vec<PathBuf>,

    /// Base directory used to display paths
    #[arg(short = 'b', long = "basedir", value_name = "PATH")]
    base_dir: Option<PathBuf>,

    /// Show dependency count summary
    #[arg(short = 's', long)]
    summary: bool,

    /// Show circular dependencies
    #[arg(short = 'c', long)]
    circular: bool,

    /// Show modules that directly depend on NAME
    #[arg(short = 'd', long, value_name = "NAME")]
    depends: Option<String>,

    /// Show modules with no incoming dependencies
    #[arg(long)]
    orphans: bool,

    /// Show modules with no dependencies
    #[arg(long)]
    leaves: bool,

    /// Exclude graph paths matching a Rust regular expression
    #[arg(short = 'x', long, value_name = "REGEXP", action = ArgAction::Append)]
    exclude: Vec<String>,

    /// Emit JSON for the selected report
    #[arg(short = 'j', long)]
    json: bool,

    /// Write the dependency graph to an image
    #[arg(short = 'i', long, value_name = "FILE")]
    image: Option<PathBuf>,

    /// Show the graph using the Graphviz DOT language
    #[arg(long)]
    dot: bool,

    /// Graphviz layout engine (dot/neato/fdp/sfdp/twopi/circo)
    #[arg(short = 'l', long, default_value = "dot", value_name = "NAME")]
    layout: String,

    /// Direction of the graph layout
    #[arg(long, default_value = "LR", value_name = "DIRECTION")]
    rankdir: String,

    /// Disable colors in graph output
    #[arg(long = "no-color", action = ArgAction::SetFalse, default_value_t = true)]
    color: bool,

    /// Comma-separated source extensions
    #[arg(long, value_name = "LIST", value_delimiter = ',')]
    extensions: Vec<String>,

    /// Force one TypeScript configuration for all source files
    #[arg(long = "ts-config", value_name = "FILE")]
    ts_config: Option<PathBuf>,

    /// Include resolved npm package entrypoints as shallow leaf edges
    #[arg(long)]
    include_npm: bool,

    /// Print non-fatal parse and resolution warnings to stderr
    #[arg(long)]
    warning: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut options = AnalysisOptions {
        base_dir: cli.base_dir.clone(),
        exclude_patterns: cli.exclude.clone(),
        tsconfig: cli
            .ts_config
            .clone()
            .map_or(TsconfigSelection::Disabled, TsconfigSelection::File),
        include_npm: cli.include_npm,
        ..AnalysisOptions::default()
    };
    if !cli.extensions.is_empty() {
        options.extensions.clone_from(&cli.extensions);
    }

    let result = analyze(&cli.paths, &options)?;
    print_report(cli, &result)?;
    if cli.warning {
        print_warnings(&result);
    }

    if cli.circular && cli.image.is_none() && !cli.dot && !result.circular().is_empty() {
        Ok(ExitCode::FAILURE)
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn print_report(cli: &Cli, result: &Analysis) -> Result<(), Box<dyn std::error::Error>> {
    let graph_options = graph_options(cli);
    if cli.summary {
        let summary = result.summary();
        if cli.json {
            let object: BTreeMap<_, _> = summary.into_iter().collect();
            print_json(&object)?;
        } else {
            for (module, count) in summary {
                println!("{count} {module}");
            }
        }
    } else if let Some(module) = &cli.depends {
        print_modules(&result.dependents(module), cli.json)?;
    } else if cli.orphans {
        print_modules(&result.orphans(), cli.json)?;
    } else if cli.leaves {
        print_modules(&result.leaves(), cli.json)?;
    } else if let Some(image_path) = &cli.image {
        let image_path = result.image(image_path, cli.circular, &graph_options)?;
        println!("Image created at {}", image_path.display());
    } else if cli.dot {
        print!("{}", result.dot(cli.circular, &graph_options)?);
    } else if cli.circular {
        let cycles = result.circular();
        if cli.json {
            print_json(&cycles)?;
        } else if cycles.is_empty() {
            println!("No circular dependency found!");
        } else {
            println!("Found {} circular dependency(s)!", cycles.len());
            for (index, cycle) in cycles.iter().enumerate() {
                println!("{}) {}", index + 1, cycle.join(" > "));
            }
        }
    } else if cli.json {
        print_json(&result.graph)?;
    } else {
        for (module, dependencies) in &result.graph {
            println!("{module}");
            for dependency in dependencies {
                println!("  {dependency}");
            }
        }
    }
    Ok(())
}

fn graph_options(cli: &Cli) -> GraphOptions {
    let options = GraphOptions {
        layout: cli.layout.clone(),
        rankdir: cli.rankdir.clone(),
        ..GraphOptions::default()
    };
    if cli.color {
        options
    } else {
        options.without_color()
    }
}

fn print_modules(modules: &[String], json: bool) -> Result<(), serde_json::Error> {
    if json {
        print_json(modules)
    } else {
        for module in modules {
            println!("{module}");
        }
        Ok(())
    }
}

fn print_json<T: Serialize + ?Sized>(value: &T) -> Result<(), serde_json::Error> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn print_warnings(result: &Analysis) {
    for warning in &result.warnings {
        let kind = match warning.kind {
            WarningKind::Parse => "parse",
            WarningKind::Resolution => "resolution",
            WarningKind::DependencyRead => "read",
            WarningKind::UnsupportedTarget => "unsupported target",
        };
        if let Some(specifier) = &warning.specifier {
            eprintln!(
                "warning[{kind}]: {}: {specifier}: {}",
                warning.path, warning.message
            );
        } else {
            eprintln!("warning[{kind}]: {}: {}", warning.path, warning.message);
        }
    }
}
