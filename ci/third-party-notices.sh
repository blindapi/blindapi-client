#!/bin/sh
# Writes THIRD-PARTY-NOTICES at the repo's root: every crate made by others that is compiled into the
# wheels and the browser module, with its licence's text. The packages carry the file
# (python/scripts/build-wheel.sh and typescript/scripts/build.mjs copy it in).
#
#     ci/third-party-notices.sh
#
# Run it again whenever a dependency changes: the file's first line is the SHA-256 of the
# checksums Cargo.lock holds (one for every crate from the registry, so a change of our own
# version leaves it alone), and `ci/check-artifacts.py --release` refuses a package whose
# notices were made from other ones. A dependency under a licence ci/about.toml does not
# accept stops the run. The texts are the ones the crates themselves carry (nothing is
# fetched). Needs cargo-about (`cargo install cargo-about --locked --features cli`).
set -eu
cd "$(dirname "$0")/.."
PATH="$HOME/.cargo/bin:$PATH"
{
    printf 'Made from the crates of Cargo.lock whose checksums have the SHA-256 %s\n\n' "$(grep '^checksum = ' Cargo.lock | shasum -a 256 | cut -d' ' -f1)"
    cargo about generate --frozen --fail --workspace -c ci/about.toml ci/about.hbs
} > THIRD-PARTY-NOTICES.new
mv THIRD-PARTY-NOTICES.new THIRD-PARTY-NOTICES
wc -c THIRD-PARTY-NOTICES
