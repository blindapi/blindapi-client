// The package as it would be installed: packed, installed into a new project the way the
// README says, imported from there in Node, and type-checked for Node and for a bundler
// that builds for a browser. Nothing is published.
//
// Packing builds the package again without the module for tests (`prepack`), so what is
// packed never takes a made-up chain; the build for tests is put back when this is done.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';

import { PACKAGE, say, scratch } from './support.ts';

const run = (cwd: string, command: string, ...words: string[]) => execFileSync(command, words, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });

test('the packed package installs as the README says and works from there', (t) => {
  const folder = scratch('package');
  t.after(() => run(PACKAGE, process.execPath, 'scripts/build.mjs', '--test-only'));
  const packed = JSON.parse(run(PACKAGE, 'npm', 'pack', '--json', '--pack-destination', folder))[0];
  // What is packed is the module a user gets: it has no way to be told of a made-up chain.
  assert.ok(!fs.readFileSync(path.join(PACKAGE, 'wasm/blindapi_wasm.js'), 'utf8').includes('allowMadeUpChain'), 'the module for tests was packed');
  // What the module has is a list, held here: the library's own calls (`Device`), a task on
  // a page as those take it (`Form`), what a sign-in shows, the probe a page is looked at
  // with, the logger, the display at a terminal (`Display`), and the one function a page's web worker calls (`makePart`: a part of
  // the device's keys, from an order only the library writes). The library's pieces one at a time (keys, sealers, a page's
  // bytes, the counts under a key) are in the module for tests alone, in neither this
  // one's code nor its types, so no path into an installed package reaches one.
  const types = fs.readFileSync(path.join(PACKAGE, 'wasm/blindapi_wasm.d.ts'), 'utf8');
  const exported = [...types.matchAll(/^export (?:default )?(?:class|function) (\w+)/gm)].map((found) => found[1]!).sort();
  assert.deepEqual(exported, ['Device', 'Display', 'Form', 'OwnStore', 'SignInOffer', '__wbg_init', 'cutShort', 'initSync', 'isApiKey', 'isWholeApiKey', 'makePart', 'probe', 'setLogger', 'showsByItself', 'stillSending', 'testOnly', 'trouble', 'write']);
  const shipped = fs.readFileSync(path.join(PACKAGE, 'wasm/blindapi_wasm.js'), 'utf8');
  for (const absent of ['Sealer', 'finishOnASavedSnapshotWithNoLookAtThePage', 'sealer_', 'keys_new', 'countPage', 'freshSecret']) {
    assert.ok(!shipped.includes(absent), `the module has ${absent}`);
  }
  const names: string[] = packed.files.map((file: { path: string }) => file.path);
  for (const name of ['package.json', 'README.md', 'dist/node.js', 'dist/node.d.ts', 'dist/browser.js', 'dist/browser.d.ts', 'dist/key-worker.js', 'dist/playwright.js', 'wasm/blindapi_wasm.js', 'wasm/blindapi_wasm_bg.wasm']) {
    assert.ok(names.includes(name), name);
  }
  assert.ok(!names.some((name) => /^(test|examples|node_modules)\//.test(name)), 'only what runs is packed, and its source');
  // What runs can be read: a map beside every compiled file leads to its source, which is here.
  for (const name of names.filter((name) => /^dist\/.*(\.js|\.d\.ts)$/.test(name))) {
    assert.ok(names.includes(`${name}.map`), name);
    const { sources } = JSON.parse(fs.readFileSync(path.join(PACKAGE, `${name}.map`), 'utf8')) as { sources: string[] };
    for (const source of sources) assert.ok(names.includes(source.replace(/^\.\.\//, '')), `${name}: ${source}`);
  }
  // Nothing in it names a folder of the machine that built it.
  const home = process.env.HOME!;
  for (const name of ['wasm/blindapi_wasm_bg.wasm', 'dist/node.js', 'wasm/blindapi_wasm.js']) {
    assert.ok(!fs.readFileSync(path.join(PACKAGE, name)).includes(home), name);
  }

  const readme = fs.readFileSync(path.join(PACKAGE, 'README.md'), 'utf8');
  const install = /```sh\n(.*)\n/.exec(readme)![1]!;
  assert.equal(install, 'npm install blindapi@alpha playwright');
  const project = path.join(folder, 'project');
  fs.mkdirSync(project);
  fs.writeFileSync(path.join(project, 'package.json'), '{ "name": "try-blindapi", "private": true, "type": "module" }');
  fs.renameSync(path.join(folder, packed.filename), path.join(project, 'blindapi.tgz'));
  // The tarball stands in for the one the registry would give.
  run(project, 'npm', ...install.replace('blindapi@alpha', './blindapi.tgz').split(' ').slice(1), '--no-audit', '--no-fund', '--prefer-offline');

  fs.writeFileSync(
    path.join(project, 'try.ts'),
    `import { BlindAPI, MemoryStore, Vault } from 'blindapi';
import { PlaywrightBrowser } from 'blindapi/playwright';

const send: typeof fetch = async () => new Response('{"totals": {"pages": 0, "ciphertexts": 0, "compute_seconds": 0}, "pages": []}');
const client = new BlindAPI({ baseUrl: 'https://api.example', token: 'a-test-token-c41f9e0b72', store: new MemoryStore(), fetch: send });
const usage = await client.usage();
console.log(usage.totals.pages, String(new Vault({ email: 'maya@example.com' })), typeof PlaywrightBrowser, import.meta.resolve('blindapi'));
`,
  );
  const shown = run(project, process.execPath, 'try.ts');
  assert.match(shown, /^0 Vault\(1 entries\) function file:.*\/project\/node_modules\/blindapi\/dist\/node\.js\n$/);

  // The package has two doors, itself and its Playwright adapter. The module inside it is
  // not one: Node refuses to import it by its path.
  fs.writeFileSync(path.join(project, 'inside.ts'), `await import('blindapi/wasm/blindapi_wasm.js');\n`);
  assert.throws(() => run(project, process.execPath, 'inside.ts'), /ERR_PACKAGE_PATH_NOT_EXPORTED/);

  // Its types, as Node resolves them and as a bundler for a browser does.
  const tsc = path.join(PACKAGE, 'node_modules/.bin/tsc');
  const common = ['--noEmit', '--strict', '--target', 'es2022', '--skipLibCheck', '--lib', 'es2023,dom'];
  run(project, tsc, ...common, '--module', 'nodenext', '--types', 'node', '--typeRoots', path.join(PACKAGE, 'node_modules/@types'), 'try.ts');
  fs.writeFileSync(path.join(project, 'page.ts'), `import { BlindAPI, IndexedDBStore } from 'blindapi';\nexport const client = new BlindAPI({ baseUrl: 'https://api.example', store: new IndexedDBStore('mine') });\n`);
  run(project, tsc, ...common, '--module', 'esnext', '--moduleResolution', 'bundler', '--customConditions', 'browser', 'page.ts');
  say(`the package: ${packed.filename}, ${(packed.size / 1e6).toFixed(1)} MB packed, ${names.length} files; installed, run in Node and type-checked for Node and for a browser`);
  fs.rmSync(folder, { recursive: true });
});
