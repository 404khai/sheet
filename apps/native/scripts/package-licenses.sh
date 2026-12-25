#!/usr/bin/env bash
set -euo pipefail

native="$(cd "$(dirname "$0")/.." && pwd)"
dest="${1:?usage: bash package-licenses.sh <package-directory>}"
mkdir -p "$dest/licenses"
install -m644 "$native/../../LICENSE" "$native/crates/sheet-shaders/data/LICENSE-paper-shaders" "$dest/"
install -m644 "$native/notices/LICENSE-rune" "$native/notices/LICENSE-rune-text" "$dest/licenses/"
for notice in \
  apps/sheet/fonts/OFL.txt \
  apps/sheet/icons/agents/README.md \
  apps/sheet/icons/agents/LICENSE-Devicon \
  apps/sheet/icons/agents/LICENSE-LobeHub \
  crates/sheet-icons/data/LICENSE-hugeicons.md \
  crates/sheet-icons/data/LICENSE-lucide \
  crates/sheet-icons/data/LICENSE-phosphor \
  crates/sheet-render/fonts/OFL.txt \
  vendor/grafta-figfile/LICENSE
do
  mkdir -p "$dest/licenses/${notice%/*}"
  install -m644 "$native/$notice" "$dest/licenses/$notice"
done
