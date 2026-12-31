#!/usr/bin/env bash
# Build the x86-64 AppImage from the same binaries and notices as the folder update.
set -euo pipefail

package="${1:?usage: bundle-appimage.sh <package-directory> <output.AppImage>}"
output="${2:?usage: bundle-appimage.sh <package-directory> <output.AppImage>}"
native="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Type 2 images are the runtime followed immediately by a SquashFS filesystem.
curl -fsSL --retry 3 https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 -o "$work/runtime"
echo "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  $work/runtime" | sha256sum --check

app="$work/Sheet.AppDir"
mkdir -p "$app/usr"
cp -a "$package"/{bin,icons,LICENSE,LICENSE-paper-shaders,licenses} "$app/usr/"
install -m755 "$native/scripts/install-linux-desktop.sh" "$app/usr/install-desktop.sh"
install -m644 "$native/notices/LICENSE-appimage-runtime" "$app/usr/licenses/"
install -m755 "$native/scripts/AppRun" "$app/AppRun"
XDG_DATA_HOME="$app/usr/share" "$app/usr/install-desktop.sh" sheet >/dev/null
ln -s usr/share/applications/design.sheet.desktop "$app/design.sheet.desktop"
ln -s usr/share/icons/hicolor/256x256/apps/design.sheet.png "$app/design.sheet.png"
ln -s design.sheet.png "$app/.DirIcon"
desktop-file-validate "$app/design.sheet.desktop"

mksquashfs "$app" "$work/sheet.squashfs" -noappend -all-root -no-progress -comp zstd
cat "$work/runtime" "$work/sheet.squashfs" > "$work/Sheet.AppImage"
chmod 755 "$work/Sheet.AppImage"
# Exercise the real entry point even on a runner without FUSE.
version=$("$work/Sheet.AppImage" --appimage-extract-and-run --version)
if [[ -z "$version" || "$version" != "$("$package/bin/sheet" --version)" ]]; then
  echo "The AppImage did not launch the packaged Sheet version." >&2
  exit 1
fi
mv "$work/Sheet.AppImage" "$output"
