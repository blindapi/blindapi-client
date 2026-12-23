#!/bin/sh
# Builds everything a release uploads into OUT, on a Mac, and checks it. It uploads nothing.
#
#     ci/build-release.sh OUT [python|npm|all] [COMMIT]
#
# The build is of a commit, never of the working tree: COMMIT (HEAD when none is named) is
# copied into OUT/src and built there, with a build folder of its own, so that nothing half-edited
# and nothing built for tests can reach a package. OUT then holds the source distribution and
# the four wheels (macOS and Linux, arm64 and x86_64), the npm tarball, and COMMIT, the commit
# they were built from; with `python` or `npm`, that package alone. OUT may be inside the
# checkout. Without git (the source downloaded as an archive) the build is of this folder, and
# a file COMMIT in it has to say which commit that is.
#
# The packages are the source of that commit and what is compiled from it. Added in the copy
# is the commit itself, in three places: `Commit` among the project's addresses
# (python/pyproject.toml) with the file python/COMMIT, `gitHead` in typescript/package.json, and
# typescript/wasm/SOURCE.md, which says how the WebAssembly module was built. And
# `"private": true` is taken out of typescript/package.json.
#
# A build of the same commit is meant to give the same files: the compiler is pinned in
# rust-toolchain.toml, maturin and zig in python/scripts, wasm-bindgen by Cargo.lock and
# TypeScript by its lock file, and every date is the commit's. Releases are built with Node
# 24.18.0 and npm 11.16.0.
#
# The last step is `ci/check-artifacts.py --release`, which fails while anything still
# stands between the build and a registry. A Windows wheel is not built.
set -eu
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "$0")/.."
# Only at the top of a checkout: OUT/src, and an archive unpacked inside some other checkout, are
# in one too when that is where OUT is, and would otherwise be taken for it.
if above=$(git rev-parse --show-prefix 2>/dev/null) && [ -z "$above" ]; then
    mkdir -p "${out:?}/src"
    # Everything but the build folder goes, so that a file the commit no longer has is not packed.
    find "${out:?}/src" -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {} +
    git archive "${3:-HEAD}" | tar -x -C "$out/src"
    git rev-parse "${3:-HEAD}" > "$out/COMMIT"
    SOURCE_DATE_EPOCH=$(git show -s --format=%ct "${3:-HEAD}^{commit}")
    export SOURCE_DATE_EPOCH
    exec "$out/src/ci/build-release.sh" "$out" "${2:-all}"
fi
if [ ! -f "$out/COMMIT" ]; then
    cp COMMIT "$out/COMMIT" || { echo "no git here and no file COMMIT: which commit is this?" >&2; exit 2; }
fi
commit=$(cat "$out/COMMIT")
: "${SOURCE_DATE_EPOCH:?without git, set it to the time of the commit (git show -s --format=%ct)}"
source=https://github.com/blindapi/blindapi-client
# What an earlier build left.
rm -f python/dist/*.whl python/dist/*.tar.gz typescript/blindapi-*.tgz "${out:?}"/*.whl "${out:?}"/*.tar.gz "${out:?}"/*.tgz
what=${2:-all}
if [ "$what" != npm ]; then
    echo "$commit" > python/COMMIT
    grep -q '^Commit = ' python/pyproject.toml || python3 - "$source/commit/$commit" <<'ADDRESS'
import pathlib, re, sys
file = pathlib.Path("python/pyproject.toml")
file.write_text(re.sub(r"(?m)^Source = .*$", lambda line: f'{line[0]}\nCommit = "{sys.argv[1]}"', file.read_text(), count=1))
ADDRESS
    python/scripts/build-sdist.sh
    for target in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu; do
        python/scripts/build-wheel.sh "$target"
    done
    cp python/dist/*.whl python/dist/*.tar.gz "$out/"
fi
if [ "$what" != python ]; then
    # `"private": true` in the repo is what keeps `npm publish` from working on a checkout by
    # accident; a release is packed from this copy of the commit, where it is taken out.
    # Uploading one names the tag, always:
    #     npm publish --tag alpha OUT/blindapi-VERSION.tgz
    # Handed a tarball, npm does not read the tag the package names (`publishConfig`) and
    # would move `latest`, which is what a plain `npm install blindapi` gives.
    (cd typescript && npm ci --no-audit --no-fund && npm pkg delete private && npm pkg set gitHead="$commit")
    mkdir -p typescript/wasm
    cat > typescript/wasm/SOURCE.md <<SOURCE
# Where blindapi_wasm_bg.wasm comes from

It is compiled from the Rust source at $source/tree/$commit: the folders \`crypto\`, \`page\`, \`text\`, \`sdk\` and \`wasm\`, with the dependencies \`Cargo.lock\` names. To build it yourself, in a clone of that commit, with rustup installed:

    wasm/build.sh

It was built with $(PATH="$HOME/.cargo/bin:$PATH" rustc --version). The names of the Rust functions are taken out of it (\`--remove-name-section\` of wasm-bindgen). blindapi_wasm.js and blindapi_wasm.d.ts beside it are written by wasm-bindgen.
SOURCE
    (cd typescript && npm pack --pack-destination "$out")
fi
# Whatever was built, by its ending: nothing else is ever in OUT.
python3 ci/check-artifacts.py --release $(ls "$out"/*.whl "$out"/*.tar.gz "$out"/*.tgz 2>/dev/null)
