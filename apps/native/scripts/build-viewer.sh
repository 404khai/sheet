#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_STRIP=none
cargo build --locked --release -p sheet-viewer --target wasm32-unknown-unknown
out=crates/sheet-server/viewer
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$work" --out-name app \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/sheet_viewer.wasm"
cp apps/viewer/boot.js "$work/"
esbuild "$work/boot.js" --bundle --format=esm --minify --log-override:duplicate-object-key=silent --outfile="$work/viewer.js"
mkdir -p "$out"
gzip -9nc "$work/app_bg.wasm" > "$out/viewer.wasm.gz"
gzip -9nc "$work/viewer.js" > "$out/viewer.js.gz"
python3 - "$out" <<'PY'
import hashlib, pathlib, sys
out = pathlib.Path(sys.argv[1])
build = hashlib.sha256()
for name in ('viewer.js.gz', 'viewer.wasm.gz'):
    build.update((out / name).read_bytes())
html = pathlib.Path('apps/viewer/index.html').read_text()
(out / 'index.html').write_text(html.replace('BUILD_ID', build.hexdigest()[:16]))
PY
wc -c "$out"/*.gz
