// The WebAssembly module in Node, read once from the package's own files.

import { readFile } from 'node:fs/promises';

import init, * as wasm from '../wasm/blindapi_wasm.js';
import type { Wasm } from './native.js';

let loaded: Promise<Wasm> | undefined;

export function load(): Promise<Wasm> {
  loaded ??= readFile(new URL('../wasm/blindapi_wasm_bg.wasm', import.meta.url))
    .then((module_or_path) => init({ module_or_path }))
    .then(() => wasm);
  return loaded;
}
