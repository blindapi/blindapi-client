// Two ends that are found in time: a disk with too little room, before anything is fetched or
// made, and an answer larger than the library takes, before all of it is read. Both limits are
// the Rust library's (`sdk/src/room.rs`, `ANSWER_BYTES`); the package measures.

import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';

import { BlindAPI, FolderStore, MemoryStore, StoreError, UnreachableError } from 'blindapi';
import type { Room } from 'blindapi';

import { FakeService } from './fake-service.ts';
import { CLIENT, E2E, programFile, scratch } from './support.ts';

const PARAMS = fs.readFileSync(path.join(E2E, 'params.txt'), 'utf8');
const FORMS = fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin'));

// What the module is, for a store as a page passes one in, which may say how much room it has
// (a Node program's own store says none, and the package's folder says what the system says).
const wasm = await import('../wasm/blindapi_wasm.js');
await wasm.default({ module_or_path: fs.readFileSync(path.join(CLIENT, 'typescript/wasm/blindapi_wasm_bg.wasm')) });

/** A page's store that says how much room it has. */
class Small {
  readonly kept = new MemoryStore();
  left: Room | undefined;
  get = (name: string) => this.kept.get(name);
  put = (name: string, bytes: Uint8Array) => this.kept.put(name, bytes);
  putNew = (name: string, bytes: Uint8Array) => this.kept.putNew(name, bytes);
  remove = (name: string) => this.kept.remove(name);
  update = (name: string, change: (kept: Uint8Array | undefined) => Uint8Array | undefined) => this.kept.update(name, change);
  async room(): Promise<Room | undefined> {
    return this.left;
  }
}

test('a place with too little room is found out before anything is fetched or made', async () => {
  const service = new FakeService(PARAMS, undefined, FORMS);
  const store = new Small();
  const send = async (method: string, url: string, headers: [string, string][], body: Uint8Array | undefined) => {
    const answer = await service.fetch(url, { method, headers, body: body as BodyInit | undefined });
    return { status: answer.status, headers: [...answer.headers], body: new Uint8Array(await answer.arrayBuffer()) };
  };
  const device = new wasm.Device(service.base, 'scribe', send, store, false, undefined);
  device.sign('a-test-token-c41f9e0b72');
  store.left = { free: 3_000_000, place: 'a small place', setting: 'Or put it elsewhere.' };
  await assert.rejects(device.setUp(undefined, false) as Promise<unknown>, (failure: Error & { kind?: string }) => {
    assert.equal(failure.kind, 'store');
    assert.match(failure.message, /not enough free space in a small place\. This needs about \d+ MB and 3 MB is free\. Nothing was started\..* Or put it elsewhere\.$/);
    return true;
  });
  assert.deepEqual([service.log, store.kept.names()], [['GET /api/blindapi/release/'], []]);
  // A store that cannot say is no reason to stop.
  store.left = undefined;
  await device.setUp(undefined, false);
  device.free();
  // The folder says what the system says, and where to set another.
  const folder = new FolderStore(path.join(scratch('room'), 'home'));
  const { free, place, setting } = (await folder.room())!;
  assert.ok(free > 0 && place === folder.path && setting!.includes('$BLINDAPI_HOME'));
});

test('what does not fit in a folder leaves nothing half written, and what was there stays', { skip: process.platform === 'win32' }, async () => {
  const home = path.join(scratch('full'), 'home');
  const program = programFile(`
import { FolderStore } from 'blindapi';
// (A file larger than this shell lets one be is an error of the same kind as a full disk.)
process.on('SIGXFSZ', () => undefined);
const store = new FolderStore(${JSON.stringify(home)});
await store.put('there.bin', new Uint8Array(100).fill(1));
const said = [];
for (const how of ['put', 'putNew'] as const) {
  await store[how](how === 'put' ? 'there.bin' : 'new.bin', new Uint8Array(3_000_000)).catch((failure) => said.push([failure.name, failure.message]));
}
await store.putNew('there.bin', new Uint8Array(1)).catch((failure) => said.push(failure.code));
console.log(JSON.stringify([said, (await store.get('there.bin'))!.length]));
`);
  const out = await new Promise<string>((resolve, reject) => execFile('sh', ['-c', `ulimit -f 1024; exec "$0" "$1"`, process.execPath, program], (failure, out, err) => (failure ? reject(new Error(err)) : resolve(out))));
  const [said, size] = JSON.parse(out) as [[string, string][], number];
  assert.equal(size, 100);
  assert.deepEqual(said.map(([name]) => name), ['StoreError', 'StoreError', 'E']);
  for (const [, message] of said.slice(0, 2)) assert.match(message, /^there is no space left for .*\. What was half written is gone; make some space, and try again$/);
  assert.deepEqual(fs.readdirSync(home), ['there.bin']);
});

test('an answer that does not end is not read past the limit', async () => {
  // The same bytes again and again, so that this test holds one piece of them.
  const piece = new Uint8Array(16 << 20);
  let [given, cancelled] = [0, false];
  const endless: typeof fetch = async () =>
    new Response(new ReadableStream({ pull: (into) => (given += 1, into.enqueue(piece)), cancel: () => void (cancelled = true) }, { highWaterMark: 0 }));
  const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: 'a-test-token-c41f9e0b72', store: new MemoryStore(), fetch: endless });
  await assert.rejects(client.usage(), (failure: Error) => failure instanceof UnreachableError && failure.message.includes('AnswerTooLargeError'));
  assert.deepEqual([given, cancelled], [(1 << 30) / piece.length + 1, true]);
});
