# Sheet Documentation

Welcome to Sheet's documentation. Start with the root [README](../README.md) for a quick overview, or jump straight to a guide below.

## Guides

| Guide | Audience | Summary |
| --- | --- | --- |
| [Installation & Packaging](./installation.md) | Users & maintainers | Release artifacts, OS prerequisites, building from source, macOS DMG, signed in-app updates, Linux desktop entry, and optional website setup |
| [Editor Workflows](./workflows.md) | Designers & developers | Canvas & CSS layout, pages, frames, variables, icons, shaders, components & JSX/TSX code sync, Play & motion, Figma/HTML import, reviews, history, exports, settings, and keyboard shortcuts |
| [Project folders](./projects.md) | Everyone | Keep designs as files in `designs/` next to your code, and how files and canvas stay in sync |
| [Git & visual review](./git.md) | Designers, developers & agents | Version designs with Git, see and restore commits in History, and compare changed frames in a pull request |
| [MCP Server & Agents](./mcp-and-agents.md) | AI-assisted users & integrators | Streamable HTTP and stdio MCP server, connecting all 7 supported agents, installing the design skill, 59-tool overview, local endpoints, data files, environment variables, and backups |
| [Browser Capture](./browser-capture.md) | Designers & agents | Using the Sheet Web Capture Chrome extension and the `captureWebsite` MCP tool, plus fidelity limits |
| [Developer & Testing Guide](./development.md) | Contributors | Native Rust + Rune workspace architecture, crate map, rendering & compositor behavior, test suites, headless snapshot tooling, Play smoke replay, and CI release workflow |
| [Figma Acceptance Checks](./figma-acceptance.md) | Contributors | Optional external corpus checks for Figma clipboard paste, `.fig` Auto Layout geometry, and PNG thumbnail comparison |
| [Performance & Benchmarks](./performance.md) | Contributors | Agent design benchmarks (time, tokens, environment) plus native Rune latency, concurrent MCP, Play hover, and GPU shader suites |
| [Troubleshooting](./troubleshooting.md) | Everyone | Fixing build, updater, MCP port, agent config, Figma import, browser capture, asset/export, and Play issues |

## Reference, legal, and attributions

- [Sheet Design Guide Skill](../skills/sheet-design-guide/SKILL.md) — The authoring, verification, and tool-workflow skill installed by **Settings → Agents → Install skill**
- [Attributions & Third-Party Licenses](./attributions.md) — Root [MIT License](../LICENSE) plus licenses for Hugeicons, Lucide, Phosphor, Paper Shaders, bundled fonts, agent logos, and vendored crates
- [Privacy Policy](./legal/PRIVACY.md) — Draft privacy policy for the local desktop app and website
- [Terms of Service](./legal/TERMS.md) — Draft terms of service
