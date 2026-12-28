// A key's page budget and its count of failed replies (the Rust library's `sdk/src/tally.rs`
// has the numbers and the analysis), reached through this
// package's own calls against a service that does the opposite of what the protocol says.
// The routine is the library's (`sdk/tests/budget.rs` holds it to its rules); what is held
// here is that the package's calls go through it, and that a store shared by programs or
// tabs keeps the count.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';

import { BlindAPI, KeyRetiredError, MemoryStore, NotSetUpError, UnusableError, Vault } from 'blindapi';
import type { OwnStore, SetupProgress, Step } from 'blindapi';

import { FakeService } from './fake-service.ts';
import { CLIENT, E2E, PACKAGE, countOfKey, fixturePages, fixtureTexts, referenceReply } from './support.ts';

// Made up: no service gave this out.
const TOKEN = 'a-made-up-token-4f1c9a';
const PARAMS = fs.readFileSync(path.join(E2E, 'params.txt'), 'utf8');
const FORMS = fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin'));
const PAGE = fixturePages().get('signin-5-0')!;
const HOST = new URL(/Page URL:\s*(\S+)/.exec(PAGE.snapshot)![1]!).hostname;
// What the test's answerer needs of the module: a sealer for the device's own key, which no
// real answerer ever has.
const wasm = await import('../wasm/blindapi_wasm.js');
await wasm.default({ module_or_path: fs.readFileSync(path.join(PACKAGE, 'wasm/blindapi_wasm_bg.wasm')) });

/** The name of the count of the key a store keeps now (the first, or of one kind of work). */
async function counting(store: MemoryStore, kind = ''): Promise<string> {
  const secret = store.names().find((name) => name.startsWith(`secret-${kind}`))!;
  return countOfKey(secret, (await store.get(secret))!);
}

function made(store = new MemoryStore()) {
  const service = new FakeService(PARAMS, undefined, FORMS);
  const client = (onSetUp?: (progress: SetupProgress) => void) => new BlindAPI({ baseUrl: service.base, token: TOKEN, store, fetch: service.fetch, onSetUp });
  const key = async () => (await store.get(store.names().find((name) => name.startsWith('secret-'))!))!;
  const count = async () => {
    const kept = await store.get(await counting(store));
    const said = JSON.parse(Buffer.from(kept!).toString()) as { pages: number; failed: number; retired: string | null; keys_before: number };
    // Whose count it is, the file's name says.
    return { pages: said.pages, failed: said.failed, retired: said.retired, keys_before: said.keys_before };
  };
  /** The answerer answers honestly, under the device's own key, or with what opens to nothing. */
  const answering = async (honest: boolean) => {
    const sealer = new wasm.Sealer(PARAMS, await key());
    const reply = Buffer.concat(referenceReply(PAGE).map((row) => sealer.seal(row)));
    sealer.free();
    // A reply of the right size that is no ciphertext of this device's: the page's own
    // ciphertexts, which are fresh ones and not a reply's.
    service.answerer = (sent) => (honest ? reply : sent);
  };
  /** One page of the fixture form through a new task. */
  const page = async (client: BlindAPI, honest: boolean): Promise<Step> => {
    await answering(honest);
    const task = client.scribe.task(PAGE.task, new Vault(PAGE.vault, { sites: { [PAGE.site]: [HOST] } }), { wholePage: true });
    return task.step(PAGE.snapshot, { facts: PAGE.facts });
  };
  return { service, store, client, key, count, page };
}

test('three failed replies retire a key, and the next request makes another', async () => {
  const { service, store, client, key, count, page } = made();
  await client().device.setUp({ models: ['scribe'] });
  const first = [...(await key()).subarray(0, 64)];
  const firstBundle = service.current!.id;
  // An honest page counts as a page and as nothing else.
  assert.equal((await page(client(), true)).kind, 'act');
  assert.deepEqual(await count(), { pages: 1, failed: 0, retired: null, keys_before: 0 });
  // Replies that do not open, each from a client of its own (another run of the program):
  // the task ends as it always did, and the count is the store's.
  for (let failed = 1; failed <= 3; failed++) {
    const step = await page(client(), false);
    assert.deepEqual([step.kind, step.kind === 'stop' && step.reason], ['stop', 'dropped']);
    assert.equal((await count()).failed, failed);
  }
  assert.equal((await count()).retired, 'failed_replies');
  // Nothing goes out under that key again. The next request, here of another run of the
  // program, makes a new key and sends its keys before it asks for a session. The client
  // whose reply was the third has begun the same beside its work, and either may be the one
  // that finishes it.
  const [sent, mark] = [service.pages, service.log.length];
  const told: SetupProgress[] = [];
  const again = client((progress) => void told.push(progress));
  await again.scribe.session();
  assert.equal(service.pages, sent);
  const calls = service.since(mark);
  assert.ok(calls.findIndex((call) => call.endsWith('/complete/')) < calls.indexOf('POST /api/blindapi/sessions/'), calls.join('\n'));
  assert.ok(told.length > 0 && told.every((progress) => progress.stage === 'renewal' || progress.stage === 'whole'));
  assert.match(told[0]!.line, /3 replies/);
  assert.ok(told.some((progress) => progress.line.includes('this device is on its next key')));
  assert.notDeepEqual([...(await key()).subarray(0, 64)], first);
  assert.notEqual(service.current!.id, firstBundle);
  assert.equal(store.names().filter((name) => name.startsWith('secret-')).length, 1);
  assert.deepEqual(await count(), { pages: 0, failed: 0, retired: null, keys_before: 1 });
  // And the device works again, on the new key.
  assert.equal((await page(again, true)).kind, 'act');
});

test('a key sends its budget of pages and not one more, whatever a service offers', async () => {
  const { service, store, client, count, page } = made();
  await client().device.setUp({ models: ['scribe'] });
  // A service that offers higher limits in everything it writes: fields this library has no
  // name for, read for nothing.
  service.rewrite = (body) => {
    for (const offered of [body, body.limits as Record<string, unknown> | undefined]) {
      if (offered) Object.assign(offered, { page_budget: 1e12, failed_replies: 1e12, key_fresh: true, pages: 0, failed: 0 });
    }
  };
  await client().device.setUp({ models: ['scribe'] });
  // A device that has sent all but one of its pages and had two replies fail (the count is
  // its own to keep; a test writes it to get there without ten thousand pages).
  const name = await counting(store);
  await store.put(name, Buffer.from(JSON.stringify({ pages: 9999, failed: 2, retired: null, keys_before: 0 })));
  // An upload cut short whose bundle the service lost, so that this device sends its keys again:
  // the same key, and the count it had.
  const noted = JSON.parse(Buffer.from((await store.get('actions-upload.json'))!).toString()) as Record<string, unknown>;
  await store.put('actions-upload.json', Buffer.from(JSON.stringify({ ...noted, done: false, bundle: 'a-bundle-the-service-lost' })));
  await client().device.setUp({ models: ['scribe'] });
  assert.deepEqual(await count(), { pages: 9999, failed: 2, retired: null, keys_before: 0 });
  const device = client();
  // No service takes a new key's keys here, so that what is seen is the limit itself: one
  // page more goes, and not another, however the request is made.
  service.refuseBundles = true;
  assert.equal((await page(device, true)).kind, 'act');
  const sent = service.pages;
  for (let again = 0; again < 2; again++) await assert.rejects(page(device, true));
  assert.equal(service.pages, sent);
  assert.deepEqual([(await count()).pages, (await count()).retired], [10000, 'page_budget']);
  // Once the service takes them, the next request is answered under a new key.
  service.refuseBundles = false;
  await client().scribe.session();
  assert.equal((await page(client(), true)).kind, 'act');
  assert.deepEqual([(await count()).pages, (await count()).keys_before], [1, 1]);
  // A count that cannot be read retires its key: nothing then says how far it had got.
  const other = made();
  await other.client().device.setUp({ models: ['scribe'] });
  await other.store.put(await counting(other.store), Buffer.from('{"pages": 0'));
  assert.match((await other.client().device.renewalDue('scribe'))!, /could not be read/);
  await other.client().scribe.session();
  assert.equal((await other.count()).keys_before, 1);
});

test('a text\'s parts that do not open are counted, and the third retires the key', async () => {
  // The text model, whose every reply here opens to nothing: a part a page, a failed reply
  // a part. The first two leave the text going, as a part that does not open always has;
  // at the third the key is retired, no further part is sent, and the caller hears why
  // instead of a result with nothing checked.
  const service = new FakeService(PARAMS, undefined, fs.readFileSync(path.join(CLIENT, 'text/tests/fixtures/client-model.bin')));
  service.also = ['tacet'];
  service.answerer = (sent) => sent;
  const store = new MemoryStore();
  const client = new BlindAPI({ baseUrl: service.base, token: TOKEN, store, fetch: service.fetch });
  await client.device.setUp({ models: ['tacet'] });
  const long = fixtureTexts().reduce((a, b) => (b.windows.length > a.windows.length ? b : a));
  assert.ok(long.windows.length > 3);
  await assert.rejects(client.tacet.find(long.text), (failure: Error) => failure instanceof KeyRetiredError && /3 replies/.test(failure.message));
  assert.equal(service.pages, 3);
  const name = await counting(store, 'spans');
  const count = JSON.parse(Buffer.from((await store.get(name))!).toString());
  assert.deepEqual([count.pages, count.failed, count.retired], [3, 3, 'failed_replies']);
  // Nothing of a text goes out under that key again: the next text finds a new one made.
  const before = await store.get(store.names().find((entry) => entry.startsWith('secret-spans-'))!);
  await assert.rejects(client.tacet.find(long.text), KeyRetiredError);
  assert.notDeepEqual(await store.get(store.names().find((entry) => entry.startsWith('secret-spans-'))!), before);
  assert.equal(service.pages, 6);
});


test('a store of the program that changes a count its own way is refused without a key, and one that cannot change in one step is refused', async () => {
  // Two programs under one key share a store. In Node only the package's own stores keep things
  // as they are and change a count with their own step (update); a store made from one is the
  // program's, sealed, and changes a count by compareAndSet, which the library tries again
  // where another program came between (sdk/src/own.rs holds that). The browser's own step is
  // held in browser.test.ts: two tabs under one key each count what they send.
  class Shared extends MemoryStore {
    override async update(name: string, change: (kept: Uint8Array | undefined) => Uint8Array | undefined): Promise<void> {
      await super.update(name, change);
    }
  }
  const before = process.env.BLINDAPI_STORE_KEY;
  delete process.env.BLINDAPI_STORE_KEY;
  try {
    assert.throws(() => new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: TOKEN, store: new Shared() }), UnusableError);
  } finally {
    if (before !== undefined) process.env.BLINDAPI_STORE_KEY = before;
  }

  // A store of the program's own that can't change a thing in one step is refused: a count read
  // and then written could be counted short by another program between the two.
  const plain = new MemoryStore();
  const alone = {
    get: (name: string) => plain.get(name),
    put: (name: string, bytes: Uint8Array) => plain.put(name, bytes),
    remove: (name: string) => plain.remove(name),
  } as unknown as OwnStore;
  assert.throws(() => new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: TOKEN, store: alone, storeKey: 'ab'.repeat(32) }), (error: Error) => error instanceof TypeError && /compareAndSet/.test(error.message));
});

test('a store whose update keeps nothing, or that has none, is an error and is not asked for ever', async () => {
  // As a page's store reaches the device: its own step, which the library asks what to keep.
  for (const [what, update] of [['an update that never asks', async () => undefined], ['no update at all', undefined]] as const) {
    const service = new FakeService(PARAMS, undefined, FORMS);
    const kept = new MemoryStore();
    const store = { get: (name: string) => kept.get(name), put: (name: string, bytes: Uint8Array) => kept.put(name, bytes), putNew: (name: string, bytes: Uint8Array) => kept.putNew(name, bytes), remove: (name: string) => kept.remove(name), update };
    const send = async (method: string, url: string, headers: [string, string][], body: Uint8Array | undefined) => {
      const answer = await service.fetch(url, { method, headers, body: body as BodyInit | undefined });
      return { status: answer.status, headers: [...answer.headers], body: new Uint8Array(await answer.arrayBuffer()) };
    };
    const device = new wasm.Device(service.base, 'scribe', send, store, false, undefined);
    device.sign(TOKEN);
    const came = await (device.setUp(undefined, false) as Promise<unknown>).then(
      () => 'set up',
      (failure: Error) => failure.message,
    );
    assert.match(came, /update/, what);
    device.free();
  }
});

test('no page reaches the service before the device has counted it', async () => {
  // Whatever sends a page (a step on a form, a part of a text), the device's own count
  // already holds that page when the request that registers it arrives. The count is the
  // first step of the one function that sends, so this holds for any caller of it.
  const watching = (service: FakeService, store: MemoryStore, kind: string) => {
    const seen: { page: number; counted: number }[] = [];
    const fetch: typeof globalThis.fetch = async (input, init) => {
      const url = String(input instanceof Request ? input.url : input);
      if (init?.method === 'POST' && /\/sessions\/[^/]+\/pages\/$/.test(url)) {
        const kept = await store.get(await counting(store, kind));
        const counted = kept ? (JSON.parse(Buffer.from(kept).toString()) as { pages: number }).pages : 0;
        seen.push({ page: service.pages + 1, counted });
      }
      return service.fetch(input, init);
    };
    return { seen, fetch };
  };

  const { service, store, page } = made();
  const forms = watching(service, store, 'actions');
  const client = new BlindAPI({ baseUrl: service.base, token: TOKEN, store, fetch: forms.fetch });
  await client.device.setUp({ models: ['scribe'] });
  assert.equal((await page(client, true)).kind, 'act');
  assert.equal((await page(client, false)).kind, 'stop');
  assert.equal((await page(client, true)).kind, 'act');
  assert.deepEqual(forms.seen, [1, 2, 3].map((n) => ({ page: n, counted: n })));

  const texts = new FakeService(PARAMS, undefined, fs.readFileSync(path.join(CLIENT, 'text/tests/fixtures/client-model.bin')));
  texts.also = ['tacet'];
  texts.answerer = (sent) => sent;
  const kept = new MemoryStore();
  const parts = watching(texts, kept, 'spans');
  const reader = new BlindAPI({ baseUrl: texts.base, token: TOKEN, store: kept, fetch: parts.fetch });
  await reader.device.setUp({ models: ['tacet'] });
  const long = fixtureTexts().reduce((a, b) => (b.windows.length > a.windows.length ? b : a));
  await assert.rejects(reader.tacet.find(long.text), KeyRetiredError);
  assert.deepEqual(parts.seen, [1, 2, 3].map((n) => ({ page: n, counted: n })));
});
