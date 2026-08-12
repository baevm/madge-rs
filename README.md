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
- Node package resolution, package exports/imports, and TypeScript path aliases.
- Deterministic text and JSON reports.

AMD/RequireJS, webpack configuration execution, Vue SFCs, Graphviz output,
Node bindings, stdin graphs, and Madge configuration files are intentionally
outside the MVP.

Exclude expressions use Rust's [`regex`](https://docs.rs/regex) syntax.
