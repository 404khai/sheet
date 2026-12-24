#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_STRIP=none
cargo build --locked --release -p sheet-viewer --target wasm32-unknown-unknown
out=crates/sheet-server/viewer
work=$(mktemp -d crates/sheet-server/.viewer.XXXXXXXX)
trap 'rm -rf "$work"' EXIT
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$work" --out-name app \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/sheet_viewer.wasm"
cp apps/viewer/boot.js "$work/"
esbuild "$work/boot.js" --bundle --format=esm --minify --log-override:duplicate-object-key=silent --outfile="$work/viewer.js"
gzip -9nc "$work/app_bg.wasm" > "$work/viewer.wasm.gz"
gzip -9nc "$work/viewer.js" > "$work/viewer.js.gz"
python3 - "$work" "$out" <<'PY'
import hashlib, pathlib, shutil, sys
work, out = map(pathlib.Path, sys.argv[1:])
build = hashlib.sha256()
assets = ('viewer.js.gz', 'viewer.wasm.gz')
for name in assets:
    build.update((work / name).read_bytes())
html = pathlib.Path('apps/viewer/index.html').read_text()
(work / 'index.html').write_text(html.replace('BUILD_ID', build.hexdigest()[:16]))

out.mkdir(exist_ok=True)
published = []
try:
    for name in (*assets, 'index.html'):
        dest, backup = out / name, work / (name + '.old')
        if dest.exists():
            shutil.copy2(dest, backup)
        (work / name).replace(dest)
        published.append((dest, backup))
except BaseException:
    for dest, backup in reversed(published):
        if backup.exists():
            backup.replace(dest)
        else:
            dest.unlink()
    raise
PY
wc -c "$out"/*.gz
