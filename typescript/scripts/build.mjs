#!/usr/bin/env node
// Builds the package: the WebAssembly module from ../wasm (built there by wasm/build.sh when
// it is missing) copied into ./wasm, and src compiled into ./dist.
//
//     node scripts/build.mjs [--wasm] [--test-only]
//
// --wasm builds the WebAssembly module again first. --test-only takes the module built for
// tests (wasm/build.sh --test-only, in ../wasm/pkg-test-only), which lets in the made-up
// chain the tests run on; `npm test` builds that way, and `npm pack` always builds without
// it (`prepack`), so what is packed is never the module for tests.
//
// What is packed can be read: dist is the compiled source with its comments and a source map
// for every file, and src is beside it. What is marked @internal is left out of the types of
// what is packed; the tests see it.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const testOnly = process.argv.includes('--test-only');
const built = path.join(here, testOnly ? '../wasm/pkg-test-only' : '../wasm/pkg');
const files = ['blindapi_wasm.js', 'blindapi_wasm.d.ts', 'blindapi_wasm_bg.wasm'];

// What the tools say goes to standard error: `npm pack --json`, which runs this first, writes
// its JSON to standard output.
const stdio = ['inherit', process.stderr, 'inherit'];

if (process.argv.includes('--wasm') || !files.every((file) => fs.existsSync(path.join(built, file)))) {
  execFileSync(path.join(here, '../wasm/build.sh'), testOnly ? ['--test-only'] : [], { stdio });
}
fs.mkdirSync(path.join(here, 'wasm'), { recursive: true });
for (const file of files) fs.copyFileSync(path.join(built, file), path.join(here, 'wasm', file));
// The licence and the third-party notices are the repo's own, copied in so that a package
// carries them.
for (const file of ['LICENSE', 'THIRD-PARTY-NOTICES']) fs.copyFileSync(path.join(here, '..', file), path.join(here, file));
fs.rmSync(path.join(here, 'dist'), { recursive: true, force: true });
execFileSync(path.join(here, 'node_modules/.bin/tsc'), ['-p', here, ...(testOnly ? [] : ['--stripInternal'])], { stdio });
