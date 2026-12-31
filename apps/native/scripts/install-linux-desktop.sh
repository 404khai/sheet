#!/usr/bin/env bash
# The AppImage passes its permanent path. Folder installs launch bin/sheet directly.
set -euo pipefail

app_dir="$(cd -- "$(dirname -- "$0")" && pwd -P)"
if [[ ! -x "$app_dir/bin/sheet" ]]; then
  printf 'Run this script from the extracted Sheet release.\n' >&2
  exit 1
fi

data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
app_id=design.sheet
for icon in "$app_dir"/icons/*.png; do
  size="${icon##*/}"
  size="${size%.png}"
  icon_dir="$data_dir/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$icon_dir"
  install -m644 "$icon" "$icon_dir/$app_id.png"
done
touch "$data_dir/icons/hicolor"

# Exec is parsed first as a desktop-entry string, then as a quoted argument.
exec_path="$(printf '%s' "${1:-$app_dir/bin/sheet}" | sed -e 's/[\\`"$]/\\&/g' -e 's/%/%%/g' -e 's/\\/\\\\/g')"
exec_path="${exec_path//$'\n'/\\n}"
exec_path="${exec_path//$'\r'/\\r}"
exec_path="${exec_path//$'\t'/\\t}"
mkdir -p "$data_dir/applications"
cat > "$data_dir/applications/$app_id.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Sheet
Exec="$exec_path"
Icon=$app_id
StartupWMClass=$app_id
Terminal=false
Categories=Graphics;
ENTRY

printf 'Sheet was added to your app menu.\n'
if [[ -n "${DISPLAY:-}" && -z "${WAYLAND_DISPLAY:-}" ]] \
  && ! PATH="$PATH:/usr/sbin:/sbin" ldconfig -p 2>/dev/null | grep -F 'libxkbcommon-x11.so.0 ' >/dev/null; then
  printf 'X11 needs libxkbcommon-x11.so.0. On Debian or Ubuntu, install libxkbcommon-x11-0 before launching Sheet.\n' >&2
fi
