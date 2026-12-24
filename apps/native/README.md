# Sheet (Native Rust Workspace)

This directory holds Sheet's native Rust + [Rune](https://github.com/anomalyco/rune) desktop app (`apps/sheet`) and MCP server (`sheet-mcp`).

```sh
cargo run -p sheet                                   # desktop app + local MCP server
cargo test --workspace                               # run all crate tests
cargo run -p sheet-server --bin sheet-mcp -- --stdio # standalone stdio MCP server
```

Detailed documentation has moved under `docs/`:

- [Project README](../../README.md) — features, install, quick start, and overview
- [Installation & Packaging](../../docs/installation.md) — prerequisites, macOS DMG bundling, Linux desktop install, and signed in-app updates
- [Developer & Testing Guide](../../docs/development.md) — crate map, rendering & compositor notes, headless snapshots, and Play smoke replay
- [Performance & Benchmarks](../../docs/performance.md) — latency and concurrent MCP benchmarks
- [Figma Acceptance Checks](../../docs/figma-acceptance.md) — optional Grida corpus clipboard, geometry, and thumbnail checks
