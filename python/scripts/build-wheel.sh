#!/bin/sh
# Builds a wheel into python/dist, with no folder of the machine that built it inside.
#
#     scripts/build-wheel.sh                              # for this machine
#     scripts/build-wheel.sh x86_64-unknown-linux-gnu     # for Linux from anywhere (also aarch64-unknown-linux-gnu)
#     scripts/build-wheel.sh x86_64-apple-darwin          # for another Mac, on a Mac
#
# One wheel a platform serves every Python from 3.9 on (the extension uses the stable ABI).
# A Linux wheel is linked with zig against an old glibc (manylinux2014), which maturin
# fetches by itself; the Rust target is added if it is missing. Nothing is uploaded.
set -eu
cd "$(dirname "$0")/.."
client=$(cd .. && pwd)
PATH="$HOME/.cargo/bin:$PATH"
# The licence and the third-party notices are the repo's own, copied in so that a wheel
# carries them (pyproject.toml names them).
cp "$client/LICENSE" "$client/THIRD-PARTY-NOTICES" .
# The commit, for `blindapi --version` (build.rs): a release's build has it in python/COMMIT.
# Its own build folder: these flags would otherwise rebuild everything for everyone else.
export CARGO_TARGET_DIR="$client/target/dist"
export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup --remap-path-prefix=$client=/blindapi-client"
# These versions and no others, so that a build of the same commit gives the same file.
maturin="maturin==1.17.0"
zig="ziglang==0.17.1"
[ -n "${SOURCE_DATE_EPOCH:-}" ] || SOURCE_DATE_EPOCH=$(git log -1 --format=%ct 2>/dev/null || echo 315532800)
export SOURCE_DATE_EPOCH
case "${1:-}" in
    "") uvx --from "$maturin" maturin build --release --out dist ;;
    *-linux-*)
        rustup target list --installed | grep -q "^$1\$" || rustup target add "$1"
        uvx --from "$maturin" --with "$zig" maturin build --release --out dist --target "$1" --zig --compatibility manylinux2014 ;;
    *)
        rustup target list --installed | grep -q "^$1\$" || rustup target add "$1"
        uvx --from "$maturin" maturin build --release --out dist --target "$1" ;;
esac
