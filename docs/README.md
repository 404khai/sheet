# Sheet Documentation

Welcome to Sheet's documentation. Start with the root [README](../README.md) for a quick overview, or jump straight to a guide below.

## Guides

| Guide | Audience | Summary |
| --- | --- | --- |
| [Installation & Packaging](./installation.md) | Users & maintainers | Published releases vs. building from `main`, OS prerequisites, macOS DMG and signed updates, Linux desktop entry, and optional website setup |
| [Editor Workflows](./workflows.md) | Designers & developers | Canvas & CSS layout, pages, frames, variables, icons, shaders, components & JSX/TSX code sync, Play & motion, Figma/HTML import, reviews, drafts, exports, settings, and keyboard shortcuts |
| [MCP Server & Agents](./mcp-and-agents.md) | AI-assisted users & integrators | Streamable HTTP and stdio MCP server, connecting all 7 supported agents, installing the design skill, 61-tool overview, local endpoints, data files, environment variables, and backups |
| [Browser Capture](./browser-capture.md) | Designers & agents | Using the Capture to Sheet Chrome extension (from source) and the `captureWebsite` MCP tool, plus fidelity limits |
| [Developer & Testing Guide](./development.md) | Contributors | Native Rust + Rune workspace architecture, crate map, rendering & compositor behavior, test suites, headless snapshot tooling, Play smoke replay, and CI release workflow |
| [Figma Acceptance Checks](./figma-acceptance.md) | Contributors | Optional external corpus checks for Figma clipboard paste, `.fig` Auto Layout geometry, and PNG thumbnail comparison |
| [Performance & Benchmarks](./performance.md) | Contributors | Reproducing the 20-workload latency, concurrent MCP, Play hover, and GPU shader benchmarks (plus the [12 December 2026 report](../apps/native/benchmarks/2026-12-12/README.md)) |
| [Troubleshooting](./troubleshooting.md) | Everyone | Fixing build, updater, MCP port, agent config, Figma import, browser capture, asset/export, and Play issues |

## Reference, legal, and attributions

- [Sheet Design Guide Skill](../skills/sheet-design-guide/SKILL.md) — The authoring, verification, and tool-workflow skill installed by **Settings → Agents → Install skill**
- [Attributions & Third-Party Licenses](./attributions.md) — Root [MIT License](../LICENSE) plus licenses for Hugeicons, Lucide, Paper Shaders, bundled fonts, agent logos, and vendored crates
- [Privacy Policy](./legal/PRIVACY.md) — Draft privacy policy for the local desktop app and website
- [Terms of Service](./legal/TERMS.md) — Draft terms of service
