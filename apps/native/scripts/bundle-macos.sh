#!/usr/bin/env bash
# Packs Sheet.app and a DMG, or just Sheet Dev.app for a debug build.
# Build sheet and sheet-mcp-launcher in the matching profile first.
set -euo pipefail

version="${1:?usage: bundle-macos.sh <version>|--dev [target-dir [keychain identity]]}"
here="$(cd "$(dirname "$0")/.." && pwd)"
target="${2:-$here/target/release}"
if [[ "$version" == --dev || "${target%/}" == */debug ]]; then
  target="${2:-$here/target/debug}"
  # Use the identity embedded by build.rs, and refuse a stale or release binary.
  plist="$(otool -XP "$target/sheet")"
  if [[ "$(plutil -extract CFBundleIdentifier raw - <<<"$plist")" != design.sheet.desktop.dev ]]; then
    echo "Expected Sheet Dev. Rebuild sheet and sheet-mcp-launcher in the debug profile." >&2
    exit 1
  fi
  app="$target/Sheet Dev.app"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  printf '%s\n' "$plist" > "$app/Contents/Info.plist"
  cp "$target/sheet" "$app/Contents/MacOS/sheet"
  cp "$target/sheet-mcp-launcher" "$app/Contents/MacOS/sheet-mcp"
  cp "$here/apps/sheet/icons/icon.icns" "$app/Contents/Resources/icon.icns"
  bash "$here/scripts/package-licenses.sh" "$app/Contents/Resources"
  codesign --force --deep --sign - "$app"
  echo "$app"
  exit 0
fi
# Find Python before the slow steps. Apple's own python3 is too old for dmgbuild.
python=
for candidate in python3 python3.{11..15}; do
  if "$candidate" -c 'import sys; sys.exit(sys.version_info < (3, 11))' 2>/dev/null; then
    python="$candidate"
    break
  fi
done
if [[ -z "$python" ]]; then
  echo "The DMG needs Python 3.11 or newer. Install it, for example with: brew install python" >&2
  exit 1
fi
out="$here/target/bundle"
app="$out/Sheet.app"

rm -rf "$out"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/sheet" "$app/Contents/MacOS/Sheet"
# `sheet-mcp` runs `Sheet mcp`: one copy of the engine in the bundle.
cp "$target/sheet-mcp-launcher" "$app/Contents/MacOS/sheet-mcp"
cp "$here/apps/sheet/icons/icon.icns" "$app/Contents/Resources/icon.icns"
bash "$here/scripts/package-licenses.sh" "$app/Contents/Resources"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Sheet</string>
  <key>CFBundleDisplayName</key><string>Sheet</string>
  <key>CFBundleIdentifier</key><string>design.sheet.desktop</string>
  <key>CFBundleURLTypes</key>
  <array><dict>
    <key>CFBundleURLName</key><string>design.sheet.desktop.design</string>
    <key>CFBundleTypeRole</key><string>Editor</string>
    <key>CFBundleURLSchemes</key><array><string>sheet</string></array>
  </dict></array>
  <key>CFBundleExecutable</key><string>Sheet</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
# Modern macOS masks the layered icon itself. Older systems use icon.icns.
xcode_major="$(xcodebuild -version 2>/dev/null | sed -n 's/^Xcode \([0-9][0-9]*\).*/\1/p' || true)"
if (( ${xcode_major:-0} >= 26 )); then
  xcrun actool "$here/apps/sheet/icons/AppIcon.icon" \
    --compile "$app/Contents/Resources" --app-icon AppIcon --platform macosx \
    --target-device mac --minimum-deployment-target 13.0 \
    --output-partial-info-plist "$out/icon-info.plist" --output-format human-readable-text
  /usr/libexec/PlistBuddy -c 'Add :CFBundleIconName string AppIcon' "$app/Contents/Info.plist"
  rm "$out/icon-info.plist"
fi
# Sign nested code first. Signing the bundle also signs its main executable.
if (( $# > 2 )); then
  sign=(--force --keychain "${3:?Missing signing keychain}" --sign "${4:?Missing signing identity}" --timestamp --options runtime)
else
  # Local builds need no Apple account.
  sign=(--force --sign -)
fi
codesign "${sign[@]}" --identifier design.sheet.desktop.mcp "$app/Contents/MacOS/sheet-mcp"
codesign "${sign[@]}" "$app"
codesign --verify --strict --deep "$app"
# The DMG window shows Sheet.app next to an Applications link to drag it onto.
# dmgbuild writes its layout and picture without opening Finder, so it also works in CI.
tools="$out/dmg-tools"
"$python" -m venv "$tools"
"$tools/bin/python" -m pip install --quiet --disable-pip-version-check \
  --only-binary :all: --require-hashes -r "$here/scripts/dmg/requirements.txt"
"$tools/bin/python" -m dmgbuild -s "$here/scripts/dmg/settings.py" \
  -D "here=$here/scripts/dmg" -D "app=$app" Sheet "$out/Sheet.dmg"
rm -rf "$tools"
# dmgbuild doesn't report a failed copy, so check what the image really holds.
mount="$out/dmg-check"
mkdir "$mount"
hdiutil attach -quiet -readonly -nobrowse -mountpoint "$mount" "$out/Sheet.dmg"
trap 'hdiutil detach -quiet -force "$mount"' EXIT
codesign --verify --strict --deep "$mount/Sheet.app"
[[ "$(readlink "$mount/Applications")" == /Applications ]]
trap - EXIT
hdiutil detach -quiet "$mount" || hdiutil detach -quiet -force "$mount"
rmdir "$mount"
echo "$out/Sheet.dmg"
