#!/bin/sh
# Builds the source distribution into python/dist: the package's Python and the Rust it is
# compiled from, with the lock file. The tests and their fixtures are in the repository alone.
# `pip install` builds it where there is no wheel for the machine, which needs Rust. Nothing
# is uploaded.
set -eu
cd "$(dirname "$0")/.."
cp ../LICENSE ../THIRD-PARTY-NOTICES .
# The same version as build-wheel.sh.
PATH="$HOME/.cargo/bin:$PATH" uvx --from "maturin==1.17.0" maturin sdist --out dist
