#!/usr/bin/env bash
# Packs the release binaries into Sheet.app and a DMG.
# Usage: native/scripts/bundle-macos.sh <version> [target-dir]
# Expects `cargo build --release -p sheet -p sheet-mcp-launcher` to have run.
set -euo pipefail

version="${1:?usage: bundle-macos.sh <version> [target-dir]}"
here="$(cd "$(dirname "$0")/.." && pwd)"
target="${2:-$here/target/release}"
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
# Ad-hoc signed, not notarized.
codesign --force --deep --sign - "$app"
# The DMG window shows Sheet.app next to an Applications link to drag it onto.
stage="$out/dmg"
mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
hdiutil create -volname Sheet -srcfolder "$stage" -ov -format UDZO "$out/Sheet.dmg"
rm -rf "$stage"
echo "$out/Sheet.dmg"
