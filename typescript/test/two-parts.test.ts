// Keys in two uploads against a service in
// memory: what the Rust library's `sdk/tests/two_parts.rs` holds its own device to, held
// here for this package's, which sends the keys itself. The first part makes a device
// ready; the rest is only the keys the whole file adds, from a root of its own; an upload
// of it cut short carries on; a rest the service could not use is sent once more and then
// left; a bundle that is no longer the account's stops it; and a first file that is not
// one to make keys for gets none.
//
// The two files are the ones the end-to-end tests share (`e2e/params.txt` and
// `e2e/first-params.txt`), which a build for tests takes.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';

import { BlindAPI, MemoryStore, NotSetUpError, UnreachableError, describeProgress } from 'blindapi';
import type { SetupProgress } from 'blindapi';

import { FakeService } from './fake-service.ts';
import { CLIENT, E2E } from './support.ts';

// Made up: no service gave this out.
const TOKEN = 'a-made-up-token-4f1c9a';
const WHOLE = fs.readFileSync(path.join(E2E, 'params.txt'), 'utf8');
const FIRST = fs.readFileSync(path.join(E2E, 'first-params.txt'), 'utf8');
const MODEL = fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin'));
const REST_CALLS = 'POST /api/blindapi/bundles/*/rest';

function made(first: string | null = FIRST, options: { keysAtOnce?: boolean } = {}) {
  const service = new FakeService(WHOLE, first ?? undefined, MODEL);
  const store = new MemoryStore();
  const client = () => new BlindAPI({ baseUrl: service.base, token: TOKEN, store, fetch: service.fetch, ...options });
  return { service, store, client };
}

/** A rest's upload that loses its connection while part 2 is on its way: the root kept for it. */
async function restCutShort(service: FakeService, store: MemoryStore, client: BlindAPI): Promise<Uint8Array> {
  service.loseRestPart = 2;
  await assert.rejects(client.device.sendRest(), UnreachableError);
  return (await rootOf(store))!;
}

/** The root the note of the rest has while that is on its way. */
async function rootOf(store: MemoryStore): Promise<Uint8Array | undefined> {
  const { root } = JSON.parse(Buffer.from((await store.get('actions-rest.json')) ?? '{}').toString()) as { root?: number[] | null };
  if (root) assert.equal(root.length, 32);
  return root ? Uint8Array.from(root) : undefined;
}

test('the first upload makes the device ready and the rest follows by itself', async () => {
  const { service, store, client } = made();
  const device = client().device;
  const told: SetupProgress[] = [];
  await device.setUp({ models: ['scribe'], onProgress: (progress) => void told.push(progress), rest: 'later' });
  const stages = told.map((progress) => progress.stage);
  assert.equal(stages.at(-1), 'ready');
  assert.ok(!stages.includes('rest') && !stages.includes('at_once') && !stages.includes('whole'));
  assert.ok(told.some((progress) => progress.stage === 'fetching' && progress.name === 'the first params.txt'));
  // The bundle is the first file's keys, registered for the first file; nothing of the rest
  // was made or sent, and no root is kept.
  const bundle = FakeService.names(FakeService.whole(service.current!));
  assert.ok(bundle.includes('auto-5') && !bundle.includes('auto-131071'), bundle.join());
  assert.ok(!service.log.some((call) => call.startsWith(REST_CALLS)));
  assert.ok(store.names().includes('scribe-first-params.txt') && !store.names().includes('actions-upload-root.bin'));
  assert.deepEqual(await device.keys(), { bundle: service.current!.id, mine: true, whole: false, restState: null, restSent: 0, restSize: 0 });

  // A later start, as it is by default: nothing of the bundle is sent again, and the rest
  // goes up while the caller goes on.
  told.length = 0;
  const mark = service.log.length;
  await device.setUp({ models: ['scribe'], onProgress: (progress) => void told.push(progress) });
  assert.deepEqual(told.map((progress) => progress.stage), ['release', 'ready']);
  assert.deepEqual(await device.rest, { outcome: 'arrived' });
  const calls = service.since(mark).filter((call) => call.includes('/rest'));
  assert.equal(calls[0], `${REST_CALLS}/`);
  assert.equal(calls.at(-1), `${REST_CALLS}/complete/`);
  // Only the key the whole file adds, and none the first part brought.
  const rest = FakeService.whole(service.current!.rest!);
  assert.deepEqual(FakeService.names(rest), ['auto-131071']);
  assert.deepEqual(told.at(-1), { stage: 'whole', line: 'One-time set-up complete: the service holds every key of this device.' });
  const last = told.at(-2)!;
  assert.deepEqual({ ...last, line: '' }, { stage: 'rest', done: rest.length, total: rest.length, line: '' });
  assert.match(describeProgress(last), /^one-time set-up, the rest: sent \d+\.\d MB of \d+\.\d MB$/);
  assert.equal(await rootOf(store), undefined);
  const held = await device.keys();
  assert.deepEqual([held?.mine, held?.whole, held?.restState, held?.restSent], [true, true, 'ready', rest.length]);

  // Asked again: one question, nothing sent.
  const again = service.log.length;
  assert.deepEqual(await device.sendRest(), { outcome: 'arrived' });
  assert.deepEqual(service.since(again), ['GET /api/blindapi/bundles/*/']);
});

test('a rest cut short carries on with the parts still missing, from the same root', async () => {
  const { service, store, client } = made();
  await client().device.setUp({ models: ['scribe'], rest: 'later' });
  const root = await restCutShort(service, store, client());
  assert.deepEqual(service.restPartsReceived, [1]);
  const first = Buffer.from(service.current!.rest!.parts.get(1)!);
  // Another run of the program: nothing is registered again, part 1 is not sent again.
  const mark = service.log.length;
  assert.deepEqual(await client().device.sendRest(), { outcome: 'arrived' });
  assert.ok(!service.since(mark).includes(`${REST_CALLS}/`));
  const parts = service.current!.rest!.parts.size;
  assert.deepEqual(service.restPartsReceived.toSorted(), Array.from({ length: parts }, (_, index) => index + 1));
  assert.ok(first.equals(service.current!.rest!.parts.get(1)!));
  assert.ok((await rootOf(store)) === undefined && root.length === 32);
  // A device set up with the rest left for later says so until then.
  const other = made();
  await assert.rejects(other.client().device.sendRest(), NotSetUpError);
});

test('a rest the service could not use is sent once more, made anew, and then left', async () => {
  const { service, store, client } = made();
  const device = client().device;
  await device.setUp({ models: ['scribe'], rest: 'later' });
  service.refuseRests = 2;
  const firstRoot = await restCutShort(service, store, client());
  assert.deepEqual(await device.sendRest(), { outcome: 'arrived' });
  assert.deepEqual([(await device.keys())?.whole, (await device.keys())?.restState], [false, 'refused']);
  // Once more, by itself: from another root.
  const secondRoot = await restCutShort(service, store, client());
  assert.notDeepEqual([...secondRoot], [...firstRoot]);
  assert.deepEqual(await device.sendRest(), { outcome: 'arrived' });
  // Refused a second time: nothing more is sent by itself, and the refused rest's root does
  // not outlive it, even where the program stopped before tidying up.
  await store.put('actions-rest-root.bin', secondRoot);
  for (let asked = 0; asked < 2; asked++) {
    const mark = service.log.length;
    assert.deepEqual(await device.sendRest(), { outcome: 'refused' });
    assert.deepEqual(service.since(mark), ['GET /api/blindapi/bundles/*/']);
    assert.ok(!store.names().includes('actions-rest-root.bin') && (await rootOf(store)) === undefined);
  }
  // The set-up does not try a third time either.
  await device.setUp({ models: ['scribe'] });
  assert.deepEqual(await device.rest, { outcome: 'refused' });
  // When a person asks, it is sent again.
  assert.deepEqual(await device.sendRest({ again: true }), { outcome: 'arrived' });
  assert.equal((await device.keys())?.whole, true);
});

test('a bundle that is no longer the account\'s stops the rest, and one the service gave up is registered again', async () => {
  const { service, store, client } = made();
  const device = client().device;
  await device.setUp({ models: ['scribe'], rest: 'later' });
  const old = await restCutShort(service, store, client());
  // The service gave up the unfinished rest. Not a refusal.
  service.giveUpRest();
  service.loseRestPart = 2;
  await assert.rejects(device.sendRest(), UnreachableError);
  assert.notDeepEqual([...(await rootOf(store))!], [...old]);
  assert.equal(JSON.parse(Buffer.from((await store.get('actions-rest.json'))!).toString()).refused, 0);
  // Another device's keys take the bundle's place: the device stops, and stays stopped.
  service.replaceBundle();
  for (let asked = 0; asked < 2; asked++) {
    const mark = service.log.length;
    assert.deepEqual(await device.sendRest(), { outcome: 'gone' });
    assert.deepEqual(service.since(mark), ['GET /api/blindapi/bundles/*/']);
    // What was kept for sending is gone, the root first of all.
    assert.ok(!store.names().some((name) => name.includes('rest-root')), store.names().join());
  }
  // The service holds this device's bundle no more, and another device's is not this one's to show.
  assert.equal(await device.keys(), undefined);
});

test('a first file that is not one to make keys for gets no keys', async () => {
  // Named by another hash than its own; and the release's own file, which is no shorter.
  for (const [first, named, why] of [
    [FIRST, 'ab'.repeat(32), 'makes no keys for'],
    [WHOLE, undefined, 'all of them'],
  ] as const) {
    const { service, store, client } = made(first);
    service.firstNamed = named;
    const told: SetupProgress[] = [];
    await client().device.setUp({ models: ['scribe'], onProgress: (progress) => void told.push(progress) });
    const said = told.find((progress) => progress.stage === 'at_once');
    assert.ok(said?.stage === 'at_once' && said.name.includes(why), JSON.stringify(said));
    assert.ok(FakeService.names(FakeService.whole(service.current!)).includes('auto-131071'));
    assert.ok(!store.names().includes('scribe-first-params.txt'));
    // A file that is not on the list is not so much as fetched.
    assert.equal(service.log.includes('GET /blobs/first-params'), named === undefined);
    assert.ok(!service.log.some((call) => call.startsWith(REST_CALLS)));
  }
  // A device that wants every key in one upload, and a release that offers one upload.
  for (const { service, client } of [made(FIRST, { keysAtOnce: true }), made(null)]) {
    const device = client().device;
    await device.setUp({ models: ['scribe'] });
    assert.deepEqual(await device.rest, { outcome: 'not_needed' });
    assert.ok(!service.log.includes('GET /blobs/first-params') && (await device.keys())?.whole);
  }
});
