# Attributions & Third-Party Licenses

Sheet itself is open source under the [MIT License](../LICENSE). Bundled third-party libraries, icons, fonts, shaders, and vendored crates carry their own licenses, summarized below.

## Bundled icon sets and logos

| Asset | Source | License |
| --- | --- | --- |
| **Hugeicons** (6,990 icons) | `apps/native/crates/sheet-icons/data/` | [MIT License](../apps/native/crates/sheet-icons/data/LICENSE-hugeicons.md) |
| **Lucide** (2,100 icons) | `apps/native/crates/sheet-icons/data/` | [ISC License](../apps/native/crates/sheet-icons/data/LICENSE-lucide) |
| **Agent brand logos** (Claude Code, Codex, Cursor, GitHub Copilot, OpenCode, Antigravity) | [Lobe Icons](https://github.com/lobehub/lobe-icons) (`@lobehub/icons-static-svg` 1.106.0) — see [icons/agents/README.md](../apps/native/apps/sheet/icons/agents/README.md) | [LICENSE-LobeHub](../apps/native/apps/sheet/icons/agents/LICENSE-LobeHub) |
| **VS Code icon** | [Devicon v2.17.0](https://github.com/devicons/devicon) — see [icons/agents/README.md](../apps/native/apps/sheet/icons/agents/README.md) | [LICENSE-Devicon](../apps/native/apps/sheet/icons/agents/LICENSE-Devicon) |

## Shaders and fonts

| Asset | Location | License |
| --- | --- | --- |
| **Paper Shaders** (19 GLSL shaders) | `apps/native/crates/sheet-shaders/data/` | [Apache License 2.0](../apps/native/crates/sheet-shaders/data/LICENSE-paper-shaders) |
| **Stack Sans** (bundled desktop font) | `apps/native/apps/sheet/fonts/` | [SIL Open Font License 1.1](../apps/native/apps/sheet/fonts/OFL.txt) |
| **Website fonts & icons** (Allo, Geist, Devicon, LobeHub) | `apps/site/public/` | [allo-license.txt](../apps/site/public/fonts/allo-license.txt), [geist-license.txt](../apps/site/public/fonts/geist-license.txt), [LICENSE-Devicon](../apps/site/public/licenses/LICENSE-Devicon), [LICENSE-LobeHub](../apps/site/public/licenses/LICENSE-LobeHub) |

## Key open-source dependencies and vendored crates

- **[Rune](https://github.com/anomalyco/rune)** — Native Rust UI framework and GPU renderer powering the desktop app (including patched `apps/native/vendor/rune-fx`).
- **[Taffy](https://github.com/DioxusLabs/taffy)** — Flexbox, grid, and block layout engine.
- **[grafta-figfile](../apps/native/vendor/grafta-figfile/LICENSE)** — Vendored patched `.fig` file decoder (`apps/native/vendor/grafta-figfile`).
- **SQLite (`rusqlite`)**, **`wgpu`**, and **`naga`** — Local storage and cross-platform GPU rendering / shader translation.
