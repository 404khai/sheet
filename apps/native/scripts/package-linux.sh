#!/usr/bin/env bash
# Lays out the Linux release folder. In-app updates need the app at bin/sheet beside install.json,
# and replace the folder whole. List anything new at its top in sheet-updates (LINUX_X64).
set -euo pipefail

target="${1:?usage: package-linux.sh <cargo-target-dir> <package-directory>}"
dest="${2:?usage: package-linux.sh <cargo-target-dir> <package-directory>}"
native="$(cd "$(dirname "$0")/.." && pwd)"

mkdir -p "$dest/bin"
install -m755 "$target/sheet" "$dest/bin/sheet"
# `sheet-mcp` runs `sheet mcp`: one copy of the engine in the folder.
install -m755 "$target/sheet-mcp-launcher" "$dest/bin/sheet-mcp"
# Where both were before 1.0.5. Desktop entries and agent configs still name these.
ln -sfn bin/sheet "$dest/sheet"
ln -sfn bin/sheet-mcp "$dest/sheet-mcp"
install -m644 "$native/scripts/linux-install.json" "$dest/install.json"
install -m644 "$native/apps/sheet/icons/icon.png" "$dest/sheet.png"
cp -R "$native/apps/sheet/icons/linux" "$dest/icons"
install -m755 "$native/scripts/install-linux-desktop.sh" "$dest/install-desktop.sh"
bash "$native/scripts/package-licenses.sh" "$dest"
