#!/bin/sh
# Builds the browser package into wasm/pkg: blindapi_wasm.js and blindapi_wasm_bg.wasm, as an
# ES module a page or a worker imports (`import init, { Bundle, Keys, Task } from ...`).
#
#     wasm/build.sh                 # the module a package ships, into wasm/pkg
#     wasm/build.sh --test-only     # the module for tests, into wasm/pkg-test-only
#
# The module for tests takes made-up chains (the `test-only` feature) and is never packed:
# the npm package is packed from wasm/pkg alone.
#
# Needs rustup's toolchain: a Rust installed another way (Homebrew's, for one) has no
# WebAssembly target. The wasm-bindgen tool is built once into target/tools, at the version
# Cargo.lock names, since the tool and the library must be the same version.
set -eu
cd "$(dirname "$0")/.."
PATH="$HOME/.cargo/bin:$PATH"
rustup target list --installed | grep -q '^wasm32-unknown-unknown$' || rustup target add wasm32-unknown-unknown
version=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/[^0-9.]/, ""); print }' Cargo.lock)
tool=target/tools/bin/wasm-bindgen
if [ ! -x "$tool" ] || [ "$("$tool" --version)" != "wasm-bindgen $version" ]; then
    cargo install wasm-bindgen-cli --version "=$version" --locked --root target/tools
fi
# What is built names no folder of the machine that built it: the places a failure would
# name are the registry's and this repo's, without what they are under here.
remap="\"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo\", \"--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup\", \"--remap-path-prefix=$PWD=/blindapi-client\""
# Each kind in a build folder of its own, so that neither is taken for the other.
case "${1:-}" in
    "") out=wasm/pkg features="" built="${CARGO_TARGET_DIR:-target}" ;;
    --test-only) out=wasm/pkg-test-only features="--features test-only" built="${CARGO_TARGET_DIR:-target}/test-only" ;;
    *) echo "usage: wasm/build.sh [--test-only]" >&2; exit 2 ;;
esac
# shellcheck disable=SC2086
CARGO_TARGET_DIR="$built" cargo build --release --target wasm32-unknown-unknown -p blindapi-wasm $features --config "target.wasm32-unknown-unknown.rustflags=[$remap]"
# The names of the Rust functions (the module's name section) are for a debugger, and nothing
# a package ships has them; the module for tests keeps them, so that a failure there says where.
[ "${1:-}" = --test-only ] || strip="--remove-name-section --remove-producers-section"
# shellcheck disable=SC2086
"$tool" --target web ${strip:-} --out-dir "$out" "$built/wasm32-unknown-unknown/release/blindapi_wasm.wasm"
ls -l "$out/blindapi_wasm_bg.wasm" | awk -v out="$out" '{ printf "%s/blindapi_wasm_bg.wasm: %.1f MB\n", out, $5 / 1e6 }'
