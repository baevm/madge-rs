use std::collections::BTreeMap;
use std::io::IsTerminal;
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
            let colors = Colors::stderr(cli.color);
            eprintln!("{} {error}", colors.red_bold("error:"));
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
        print_warnings(&result, Colors::stderr(cli.color));
    }

    if cli.circular && cli.image.is_none() && !cli.dot && !result.circular().is_empty() {
        Ok(ExitCode::FAILURE)
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn print_report(cli: &Cli, result: &Analysis) -> Result<(), Box<dyn std::error::Error>> {
    let graph_options = graph_options(cli);
    let colors = Colors::stdout(cli.color && !cli.json && !cli.dot);
    if cli.summary {
        let summary = result.summary();
        if cli.json {
            let object: BTreeMap<_, _> = summary.into_iter().collect();
            print_json(&object)?;
        } else {
            for (module, count) in summary {
                println!(
                    "{} {}",
                    colors.cyan_bold(&count.to_string()),
                    colors.gray(&module)
                );
            }
        }
    } else if let Some(module) = &cli.depends {
        print_modules(&result.dependents(module), cli.json, colors)?;
    } else if cli.orphans {
        print_modules(&result.orphans(), cli.json, colors)?;
    } else if cli.leaves {
        print_modules(&result.leaves(), cli.json, colors)?;
    } else if let Some(image_path) = &cli.image {
        let image_path = result.image(image_path, cli.circular, &graph_options)?;
        println!(
            "{} {}",
            colors.bold("Image created at"),
            colors.cyan_bold(&image_path.display().to_string())
        );
    } else if cli.dot {
        print!("{}", result.dot(cli.circular, &graph_options)?);
    } else if cli.circular {
        let cycles = result.circular();
        if cli.json {
            print_json(&cycles)?;
        } else if cycles.is_empty() {
            println!("{}", colors.bold("No circular dependency found!"));
        } else {
            println!(
                "{}",
                colors.red_bold(&format!("Found {} circular dependency(s)!", cycles.len()))
            );
            for (index, cycle) in cycles.iter().enumerate() {
                let path = cycle
                    .iter()
                    .map(|module| colors.cyan_bold(module))
                    .collect::<Vec<_>>()
                    .join(&colors.dim(" > "));
                println!("{}{}", colors.dim(&format!("{}) ", index + 1)), path);
            }
        }
    } else if cli.json {
        print_json(&result.graph)?;
    } else {
        for (module, dependencies) in &result.graph {
            println!("{}", colors.cyan_bold(module));
            for dependency in dependencies {
                println!("{}", colors.gray(&format!("  {dependency}")));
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

fn print_modules(modules: &[String], json: bool, colors: Colors) -> Result<(), serde_json::Error> {
    if json {
        print_json(modules)
    } else {
        for module in modules {
            println!("{}", colors.cyan_bold(module));
        }
        Ok(())
    }
}

fn print_json<T: Serialize + ?Sized>(value: &T) -> Result<(), serde_json::Error> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn print_warnings(result: &Analysis, colors: Colors) {
    for warning in &result.warnings {
        let kind = match warning.kind {
            WarningKind::Parse => "parse",
            WarningKind::Resolution => "resolution",
            WarningKind::DependencyRead => "read",
            WarningKind::UnsupportedTarget => "unsupported target",
        };
        let prefix = colors.yellow_bold(&format!("warning[{kind}]:"));
        let path = colors.yellow(&warning.path);
        if let Some(specifier) = &warning.specifier {
            eprintln!("{prefix} {path}: {specifier}: {}", warning.message);
        } else {
            eprintln!("{prefix} {path}: {}", warning.message);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Colors {
    enabled: bool,
}

impl Colors {
    fn stdout(allowed: bool) -> Self {
        Self {
            enabled: allowed && color_environment(std::io::stdout().is_terminal()),
        }
    }

    fn stderr(allowed: bool) -> Self {
        Self {
            enabled: allowed && color_environment(std::io::stderr().is_terminal()),
        }
    }

    fn bold(self, text: &str) -> String {
        self.paint(text, "\x1b[1m", "\x1b[22m")
    }

    fn dim(self, text: &str) -> String {
        self.paint(text, "\x1b[2m", "\x1b[22m")
    }

    fn gray(self, text: &str) -> String {
        self.paint(text, "\x1b[90m", "\x1b[39m")
    }

    fn yellow(self, text: &str) -> String {
        self.paint(text, "\x1b[33m", "\x1b[39m")
    }

    fn cyan_bold(self, text: &str) -> String {
        self.paint(text, "\x1b[36m\x1b[1m", "\x1b[22m\x1b[39m")
    }

    fn red_bold(self, text: &str) -> String {
        self.paint(text, "\x1b[31m\x1b[1m", "\x1b[22m\x1b[39m")
    }

    fn yellow_bold(self, text: &str) -> String {
        self.paint(text, "\x1b[33m\x1b[1m", "\x1b[22m\x1b[39m")
    }

    fn paint(self, text: &str, open: &str, close: &str) -> String {
        if self.enabled {
            format!("{open}{text}{close}")
        } else {
            text.to_string()
        }
    }
}

fn color_environment(is_terminal: bool) -> bool {
    if let Some(force) = std::env::var_os("FORCE_COLOR") {
        return force != "0";
    }
    if std::env::var_os("NO_COLOR").is_some()
        || std::env::var_os("TERM").is_some_and(|term| term == "dumb")
    {
        return false;
    }
    is_terminal
}
