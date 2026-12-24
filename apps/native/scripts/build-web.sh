#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_STRIP=none
target=wasm32-unknown-unknown
cargo fetch --locked --target $target
# The editor compiles SQLite and tree-sitter from C, which have no libc in a page. The parser
# brings the few headers it needs; clang has the rest.
registry=${CARGO_HOME:-$HOME/.cargo}/registry/src
version=$(cargo metadata --locked --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "tree-sitter-language"))')
headers=$(ls -d "$registry"/*/tree-sitter-language-"$version"/wasm/include | head -1)
export CFLAGS_wasm32_unknown_unknown="-ffreestanding -include stddef.h -idirafter $headers"

out=crates/sheet-server/web
work=$(mktemp -d crates/sheet-server/.web.XXXXXXXX)
trap 'rm -rf "$work"' EXIT

cargo build --locked --release -p sheet-web-editor --target $target
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$work/app" --out-name app \
  "${CARGO_TARGET_DIR:-target}/$target/release/sheet_web_editor.wasm"
cp apps/web-editor/boot.js "$work/app/boot.js"
esbuild "$work/app/boot.js" --bundle --format=esm --minify --log-override:duplicate-object-key=silent --outfile="$work/app.js"
gzip -9nc "$work/app/app_bg.wasm" > "$work/app.wasm.gz"
gzip -9nc "$work/app.js" > "$work/app.js.gz"
python3 - "$work" "$out" <<'PY'
import hashlib, pathlib, shutil, sys
work, out = map(pathlib.Path, sys.argv[1:])
names = ['app.js.gz', 'app.wasm.gz', 'index.html']
build = hashlib.sha256()
for name in names[:2]:
    build.update((work / name).read_bytes())
page = pathlib.Path('apps/web-editor/index.html').read_text()
size = (work / 'app' / 'app_bg.wasm').stat().st_size
(work / 'index.html').write_text(page.replace('BUILD_ID', build.hexdigest()[:16]).replace('APP_BYTES', str(size)))

out.mkdir(exist_ok=True)
published = []
try:
    for name in names:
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
