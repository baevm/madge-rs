# madge-rs

A Rust implementation of the core [Madge](https://github.com/pahen/madge)
dependency-analysis workflow, powered by Oxc.

Requires Rust 1.94 or newer.

The `madge` executable analyzes JavaScript and TypeScript module graphs and can
report dependencies, summaries, circular dependencies, dependents, orphans,
and leaves. Run `madge --help` for the supported Madge-compatible CLI subset.

## MVP support

- JavaScript, JSX, TypeScript, and TSX (including `.mjs`, `.cjs`, `.mts`, and
  `.cts`).
- Static imports and re-exports, literal dynamic `import()`, and direct literal
  `require()` calls.
- Node package resolution and package exports/imports. TypeScript path aliases
  are enabled explicitly with `--ts-config path/to/tsconfig.json`, matching
  upstream Madge.
- Deterministic text and JSON reports.
- Graphviz DOT output and image rendering with Madge-compatible colors, layouts,
  rank direction, and circular-only graphs.

Graph visualization requires [Graphviz](https://graphviz.org/) and its `dot`
executable on `PATH`.

```sh
# Print laid-out DOT
madge --dot src

# Write an SVG image
madge --image dependency-graph.svg src

# Render only circular dependencies with a top-to-bottom layout
madge --circular --rankdir TB --image cycles.svg src
```

Human-readable reports use terminal-aware colors. Redirected output remains
plain, `--no-color` disables both terminal and graph colors, and JSON/DOT
output never contains ANSI escape sequences.

Like upstream Madge, human-readable commands begin with the processed file
count, elapsed analysis time, and warning count when applicable. This summary
is omitted for JSON and DOT output.

AMD/RequireJS, webpack configuration execution, Vue SFCs, Node bindings, stdin
graphs, and Madge configuration files are intentionally outside the MVP.

Exclude expressions use Rust's [`regex`](https://docs.rs/regex) syntax.
