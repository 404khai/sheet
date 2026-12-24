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

out=crates/sheet-server/viewer
work=$(mktemp -d crates/sheet-server/.viewer.XXXXXXXX)
trap 'rm -rf "$work"' EXIT

# One bundle per page: view-only guests never download the editor.
bundle() {
  local package=$1 name=$2 dir="$work/$2"
  cargo build --locked --release -p "$package" --target $target
  wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$dir" --out-name app \
    "${CARGO_TARGET_DIR:-target}/$target/release/${package//-/_}.wasm"
  sed "s/viewer\.wasm/$name.wasm/" apps/viewer/boot.js > "$dir/boot.js"
  esbuild "$dir/boot.js" --bundle --format=esm --minify --log-override:duplicate-object-key=silent --outfile="$work/$name.js"
  gzip -9nc "$dir/app_bg.wasm" > "$work/$name.wasm.gz"
  gzip -9nc "$work/$name.js" > "$work/$name.js.gz"
}
bundle sheet-viewer viewer
bundle sheet-web-editor editor
python3 - "$work" "$out" <<'PY'
import hashlib, pathlib, shutil, sys
work, out = map(pathlib.Path, sys.argv[1:])
names = []
for page, html in (('viewer', 'index.html'), ('editor', 'editor.html')):
    build = hashlib.sha256()
    assets = (f'{page}.js.gz', f'{page}.wasm.gz')
    for name in assets:
        build.update((work / name).read_bytes())
    text = pathlib.Path('apps/viewer/index.html').read_text().replace('/viewer.', f'/{page}.')
    (work / html).write_text(text.replace('BUILD_ID', build.hexdigest()[:16]))
    names += [*assets, html]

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
