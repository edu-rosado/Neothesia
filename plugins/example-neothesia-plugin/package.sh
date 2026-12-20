#!/bin/sh
set -eu

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo_root=$(CDPATH= cd -- "$script_dir/../.." && pwd)

cd "$repo_root"
if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
  PATH="$HOME/.cargo/bin:$PATH"
fi
cargo build -p neothesia-example-plugin --target wasm32-unknown-unknown --release

output=${1:-"$repo_root/target/neothesia-example-plugin.zip"}
case "$output" in
  /*) ;;
  *) output="$repo_root/$output" ;;
esac
mkdir -p "$(dirname -- "$output")"

staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT

cp "$script_dir/plugin.json" "$staging/plugin.json"
cp "$repo_root/target/wasm32-unknown-unknown/release/neothesia_example_plugin.wasm" \
  "$staging/neothesia_example_plugin.wasm"

rm -f "$output"
(
  cd "$staging"
  zip -q "$output" plugin.json neothesia_example_plugin.wasm
)

echo "Wrote $output"
