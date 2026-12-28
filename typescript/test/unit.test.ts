// The package with no service behind it: what it refuses, what it throws, and what it never
// shows; and that the README shows only code the end-to-end tests run.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { inspect } from 'node:util';

import {
  BlindAPI,
  BlindAPIError,
  Call,
  CapacityError,
  ENTITY_TYPES,
  FolderStore,
  Found,
  MemoryStore,
  NotFoundError,
  NotSetUpError,
  NotSignedInError,
  ProtocolError,
  RefusedError,
  ReleaseError,
  ServerError,
  StoreError,
  UnreachableError,
  UnusableError,
  Vault,
  describeProgress,
} from 'blindapi';
import type { Session } from 'blindapi';

import { FakeService } from './fake-service.ts';
import { CLIENT, E2E, PACKAGE, lowLevel, scratch, startProgram } from './support.ts';

// Made up: no service gave this out.
const TOKEN = 'a-made-up-token-4f1c9a';

/** A `fetch` that answers every request the same way and notes what it was asked. */
function canned(status = 200, body: unknown = {}) {
  const asked: { method: string; url: string; headers: Headers }[] = [];
  const send: typeof fetch = async (input, init) => {
    asked.push({ method: init?.method ?? 'GET', url: String(input), headers: new Headers(init?.headers) });
    return new Response(JSON.stringify(body), { status });
  };
  return { asked, send };
}

const shown = (value: unknown) => [String(value), JSON.stringify(value), inspect(value, { depth: 6 })].join('\n');

test('a vault shows no value', () => {
  const vault = new Vault({ email: 'maya.okafor@example.com', 'card.number': '4242424242424242' });
  assert.deepEqual(vault.keys(), ['email', 'card.number']);
  assert.equal(vault.size, 2);
  assert.equal(String(vault), 'Vault(2 entries)');
  assert.ok(!shown(vault).includes('4242') && !shown({ vault }).includes('maya'));
  assert.ok(!shown(new Call('fill e2 $card.number', 'browser_type', { target: 'e9', text: '4242424242424242' })).includes('4242'));
});

test('plain http is taken for this machine only, and the token goes only where it signs', async () => {
  const far = new BlindAPI({ baseUrl: 'http://service.example', store: new MemoryStore() });
  await assert.rejects(far.usage(), UnusableError);
  const { asked, send } = canned(200, { totals: { pages: 2, ciphertexts: 4, streams: 6, compute_seconds: 1.5 }, pages: [] });
  const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9/', token: TOKEN, store: new MemoryStore(), fetch: send });
  const usage = await client.usage();
  assert.deepEqual(usage, { totals: { pages: 2, ciphertexts: 4, streams: 6, computeSeconds: 1.5 }, pages: [] });
  assert.equal(asked[0]!.url, 'http://127.0.0.1:9/api/blindapi/usage/');
  assert.equal(asked[0]!.headers.get('Authorization'), `Bearer ${TOKEN}`);
  assert.ok(client.signedIn && client.token === TOKEN);
  assert.ok(!shown(client).includes(TOKEN) && !shown(client.scribe.task('Sign in.')).includes(TOKEN));
  assert.equal(String(client), 'BlindAPI(http://127.0.0.1:9, signed in)');
});

test('a session that got no machine is an error of its own', async () => {
  // (On a device that is set up: one that is not has no keys for a session to be with, and asks for none.)
  const service = new FakeService(fs.readFileSync(path.join(E2E, 'params.txt'), 'utf8'), undefined, fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin')));
  const client = new BlindAPI({ baseUrl: service.base, token: TOKEN, store: new MemoryStore(), fetch: service.fetch });
  await client.device.setUp({ models: ['scribe'] });
  service.rewrite = (body) => {
    if ('revision' in body && 'state' in body) Object.assign(body, { state: 'failed', reason_kind: 'capacity' });
  };
  // A program that handles what goes wrong on the service's side handles this too.
  await assert.rejects(
    lowLevel(client.scribe, (device) => device.session(undefined)),
    (failure: Error) => failure instanceof CapacityError && failure instanceof ServerError && /capacity problem on our side/.test(failure.message),
  );
});

test('what the service refuses is thrown by kind', async () => {
  const cases: [number, unknown, new (...given: never[]) => BlindAPIError][] = [
    [400, { code: 'no_bundle', detail: "Send this device's keys first." }, RefusedError],
    [401, { code: 'not_signed_in', detail: '' }, NotSignedInError],
    [404, { code: 'no_session', detail: '' }, NotFoundError],
    [500, { detail: 'oops' }, ProtocolError],
    [200, 'not what the protocol describes', ProtocolError],
  ];
  for (const [status, body, kind] of cases) {
    const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: TOKEN, store: new MemoryStore(), fetch: canned(status, body).send });
    const thrown = await client.usage().then(
      () => assert.fail('nothing was thrown'),
      (thrown: unknown) => thrown,
    );
    assert.ok(thrown instanceof kind && thrown instanceof BlindAPIError, `${status}`);
    assert.ok(!thrown.message.includes(TOKEN));
    if (thrown instanceof RefusedError) {
      // The code is what a program reads; the words are for a person.
      assert.deepEqual([thrown.code, thrown.detail], ['no_bundle', "Send this device's keys first."]);
    }
  }
  const unplugged: typeof fetch = async () => {
    throw new TypeError('fetch failed: http://127.0.0.1:9/a-link-with-a-signature');
  };
  const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: TOKEN, store: new MemoryStore(), fetch: unplugged });
  // The words name the method and never the address, which can be a link.
  await assert.rejects(client.usage(), (thrown: Error) => thrown instanceof UnreachableError && !thrown.message.includes('127.0.0.1'));
});

test('a release on parameters the library does not carry gets no keys', async () => {
  // The service names the parameters and is the party the keys are to keep out. These are
  // nobody's: a hash the library does not carry, however well the service vouches for it.
  const link = { method: 'GET', url: 'http://127.0.0.1:9/a-link', headers: {}, expires_at: '2030-01-01T00:00:00Z' };
  const unknown = 'ab'.repeat(32);
  const release = {
    name: 'scribe-1',
    model: 'scribe',
    chain: unknown,
    params: { sha256: unknown, size: 100, download: link },
    client_model: { sha256: 'cd'.repeat(32), size: 100, download: link },
    ciphertext_bytes: null,
    limits: { bundle_bytes: 1 << 30, page_ciphertexts: 8, page_bytes: 1 << 28, wait_seconds: 25 },
  };
  const { asked, send } = canned(200, release);
  const store = new MemoryStore();
  const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: TOKEN, store, fetch: send });
  const stages: string[] = [];
  const refused = await client.device.setUp({ models: ['scribe'], onProgress: (progress) => void stages.push(progress.stage) }).then(
    () => assert.fail('keys were made for parameters nobody pinned'),
    (thrown: unknown) => thrown,
  );
  assert.ok(refused instanceof ReleaseError && refused.message.includes('makes no keys') && refused.message.includes(unknown), String(refused));
  // One question was asked; nothing was fetched, made or kept.
  assert.deepEqual([asked.map((request) => request.url), stages, store.names()], [['http://127.0.0.1:9/api/blindapi/release/?model=scribe&class=actions'], ['release'], []]);
});

test('a reply is finished with a look at the page, or by a call that says it took none', async () => {
  // The module itself (the Rust library): what the package's own steps call.
  const wasm = await import('../wasm/blindapi_wasm.js');
  await wasm.default({ module_or_path: fs.readFileSync(path.join(PACKAGE, 'wasm/blindapi_wasm_bg.wasm')) });
  const params = fs.readFileSync(path.join(CLIENT, 'e2e/params.txt'), 'utf8');
  const model = fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin'));
  const pages = JSON.parse(fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/pages.json'), 'utf8')).pages as { id: string; snapshot: string; task: string; site: string; vault: [string, string][] }[];
  const page = pages.find((page) => page.id === 'signin-5-0')!;
  // The fixture's saved login belongs to the host its page came from.
  const host = new URL(/Page URL:\s*(\S+)/.exec(page.snapshot)![1]!).hostname;
  const keys = new wasm.Keys('scribe', params, model, wasm.freshSecret(params));
  const fresh = () => {
    const task = new wasm.Task(keys, page.task, JSON.stringify({ values: page.vault, sites: { [page.site]: [host] } }), true);
    assert.ok(task.read(page.snapshot));
    return task;
  };
  const noReply = new Uint8Array(0);
  // The call a device that acts makes takes what the probe said, and there is no leaving it
  // out: without it nothing is judged, and the page read is still there to be finished.
  const task = fresh();
  assert.throws(() => (task.finish as unknown as (reply: Uint8Array) => string)(noReply));
  assert.throws(() => task.finish(noReply, 'not what a probe said'));
  assert.equal(task.finish(noReply, '{}'), '{"stop":"dropped"}');
  // Judging by the snapshot alone is a call of its own, named for what it does not do.
  assert.equal(fresh().finishOnASavedSnapshotWithNoLookAtThePage(noReply), '{"stop":"dropped"}');
  const declared = fs.readFileSync(path.join(PACKAGE, 'wasm/blindapi_wasm.d.ts'), 'utf8');
  // The look is no option of the call: its type has no question mark.
  assert.ok(declared.includes('finish(reply: Uint8Array | number[], facts: string): string;'));
});

test('nothing is asked, made or kept before an account and a set-up', async () => {
  const { asked, send } = canned();
  const store = new MemoryStore();
  const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', store, fetch: send });
  await assert.rejects(client.device.setUp(), NotSignedInError);
  assert.deepEqual([asked.length, store.names()], [0, []]);
  await assert.rejects(client.scribe.release(), NotSetUpError);
  // No call takes a password: a device signs in from a browser.
  for (const gone of ['signUp', 'verifyEmail']) assert.ok(!(gone in client), gone);
});

test('a folder keeps things for its owner only and never writes over a secret', async () => {
  const home = path.join(scratch('folder'), 'home');
  const folder = new FolderStore(home);
  await folder.putNew('secret-8.bin', new Uint8Array([1, 0, 255]));
  await assert.rejects(folder.putNew('secret-8.bin', new Uint8Array(3)));
  assert.deepEqual(await folder.get('secret-8.bin'), new Uint8Array([1, 0, 255]));
  await folder.put('upload.json', new TextEncoder().encode('{}'));
  await folder.put('upload.json', new TextEncoder().encode('{"done": true}'));
  assert.equal(await folder.get('nothing'), undefined);
  await assert.rejects(folder.get('../outside'), StoreError);
  await assert.rejects(folder.put('.hidden', new Uint8Array()), StoreError);
  assert.equal(fs.statSync(home).mode & 0o777, 0o700);
  for (const name of ['secret-8.bin', 'upload.json']) assert.equal(fs.statSync(path.join(home, name)).mode & 0o777, 0o600, name);
  assert.deepEqual(fs.readdirSync(home).sort(), ['secret-8.bin', 'upload.json']);
  await folder.remove('upload.json');
  await folder.remove('upload.json');
  assert.equal(await folder.get('upload.json'), undefined);
  fs.rmSync(path.dirname(home), { recursive: true });

  const memory = new MemoryStore();
  const kept = new Uint8Array([7]);
  await memory.putNew('a', kept);
  kept[0] = 0;
  // What a store hands out is the caller's own copy, to wipe when it is done with it.
  (await memory.get('a'))!.fill(0);
  assert.deepEqual(await memory.get('a'), new Uint8Array([7]));
  await assert.rejects(memory.putNew('a', kept), StoreError);
});

test('many clients in one program wait for its end behind one listener', () => {
  const before = process.listenerCount('beforeExit');
  for (let made = 0; made < 30; made++) {
    const { sessions } = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', store: new MemoryStore() });
    sessions.opened = { id: `made-up-${made}` } as Session;
    sessions.opened = undefined;
  }
  assert.ok(process.listenerCount('beforeExit') <= before + 1);
});

test('programs on one folder each count what they change', async () => {
  // What a key has sent is counted through the store's one step (`update`). Four Node
  // programs on one folder, each adding to one count 150 times at the same moment: every
  // addition is there, which a read and then a write would not give.
  const home = path.join(scratch('counting'), 'home');
  const program = `
    import { FolderStore } from 'blindapi';
    const store = new FolderStore(process.env.BLINDAPI_HOME);
    for (let turn = 0; turn < 150; turn++) {
      await store.update('count-made-up.json', (kept) => {
        const count = kept ? JSON.parse(new TextDecoder().decode(kept)).pages : 0;
        return new TextEncoder().encode(JSON.stringify({ pages: count + 1 }));
      });
    }
  `;
  await Promise.all([0, 1, 2, 3].map(() => startProgram(program, { BLINDAPI_HOME: home })));
  const folder = new FolderStore(home);
  assert.deepEqual(JSON.parse(new TextDecoder().decode(await folder.get('count-made-up.json'))), { pages: 600 });
  // No lock is left behind, and a change that says nothing leaves the thing as it is.
  assert.deepEqual(fs.readdirSync(home), ['count-made-up.json']);
  await folder.update('count-made-up.json', () => undefined);
  assert.deepEqual(JSON.parse(new TextDecoder().decode(await folder.get('count-made-up.json'))), { pages: 600 });
  const lock = path.join(home, '.count-made-up.json.node-lock');
  const old = (seconds: number) => fs.utimesSync(lock, Date.now() / 1000 - seconds, Date.now() / 1000 - seconds);
  const add = (kept: Uint8Array | undefined) => {
    const { pages } = JSON.parse(new TextDecoder().decode(kept)) as { pages: number };
    return new TextEncoder().encode(JSON.stringify({ pages: pages + 1 }));
  };
  const pages = async () => (JSON.parse(new TextDecoder().decode(await folder.get('count-made-up.json'))) as { pages: number }).pages;
  // A lock left behind is taken over: its process runs no more and it is older than two
  // seconds, or it is older than half a minute whoever made it.
  for (const [holder, age] of [['999999999 made-up', 3], [`${process.pid} made-up`, 31]] as const) {
    fs.writeFileSync(lock, holder);
    old(age);
    await folder.update('count-made-up.json', add);
  }
  assert.equal(await pages(), 602);
  // While it is new it is waited for, though its number means nothing here: it may be a
  // holder's in another container. What that one counted is seen.
  fs.writeFileSync(lock, '999999999 made-up');
  const waiting = folder.update('count-made-up.json', add);
  await new Promise((resolve) => setTimeout(resolve, 300));
  await folder.put('count-made-up.json', new TextEncoder().encode('{"pages": 700}'));
  fs.rmSync(lock);
  await waiting;
  assert.equal(await pages(), 701);
  // Taken for dead in the middle of a change, by a program that then counted: what was read
  // is old, and it is read again.
  let slept = false;
  await folder.update('count-made-up.json', (kept) => {
    if (!slept) {
      slept = true;
      fs.writeFileSync(lock, '1 made-up');
      fs.writeFileSync(path.join(home, 'count-made-up.json'), '{"pages": 800}');
      old(31);
    }
    return add(kept);
  });
  assert.equal(await pages(), 801);
  assert.deepEqual(fs.readdirSync(home), ['count-made-up.json']);
  fs.rmSync(path.dirname(home), { recursive: true });
});

test('a result with anything unchecked is never clean', () => {
  const found = (spans: number, unchecked: number) =>
    new Found({
      spans: Array.from({ length: spans }, () => ({ start: 0, end: 4, label: 'first_name' })),
      unchecked: Array.from({ length: unchecked }, () => ({ start: 10, end: 20 })),
      complete: unchecked === 0,
      redacted: '',
      parts: 1,
    });
  assert.deepEqual([found(0, 0).clean, found(1, 0).clean, found(0, 1).clean, found(1, 1).clean], [true, false, false, false]);
});

test('progress reads as a line for a person, in the words of the library', () => {
  // The line is the library's own sentence, handed over with the progress it is for; the
  // package words none of its own.
  const line = 'one-time set-up: sent 67.1 MB of 2458.0 MB';
  assert.equal(describeProgress({ stage: 'uploading', done: 64 << 20, total: 2458e6, line }), line);
});

test('a text result with a stretch unchecked is never clean, and Heron names its model\'s types', async () => {
  const unread = new Found({ spans: [], unchecked: [{ start: 0, end: 40 }], complete: false, redacted: '[unchecked] and more', parts: 3 });
  // Nothing was found, and that is not the same as nothing being there.
  assert.ok(!unread.clean && !unread.complete);
  const whole = new Found({ spans: [{ start: 0, end: 6, label: 'person' }], unchecked: [], complete: true, redacted: '[person] left', parts: 1 });
  assert.ok(whole.complete && !whole.clean);
  assert.ok(new Found({ spans: [], unchecked: [], complete: true, redacted: 'left', parts: 1 }).clean);

  const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: TOKEN, store: new MemoryStore(), fetch: canned().send });
  assert.deepEqual([client.heron.model, client.tacet.model, client.scribe.model], ['heron', 'tacet', 'scribe']);
  await assert.rejects(client.heron.release(), NotSetUpError);
  // No wording gives leave to use the card: the program does.
  assert.ok(!(await client.scribe.task('Buy the blue jacket with my saved card.').allowed()).includes('card'));
  assert.deepEqual(await client.scribe.task('Do the thing.', undefined, { allow: ['card'] }).allowed(), ['card']);
  // The types the library names are the ones the model's own file has.
  const file = fs.readFileSync(path.join(CLIENT, 'text/tests/fixtures/heron-both-ways/client-model.bin'));
  const header = JSON.parse(file.subarray(12, 12 + file.readUInt32LE(8)).toString());
  const kinds = [...new Set((header.labels as string[]).filter((label) => label !== 'O').map((label) => label.slice(2)))].sort();
  assert.deepEqual(kinds, [...ENTITY_TYPES]);
  assert.equal(file.readUInt32LE(4), 2);
  assert.equal(header.layout.both_ways, true);
});

// What the documentation shows is code a test runs.

/** The lines of a source that say something, without their indentation. */
const lines = (source: string) => source.split('\n').map((line) => line.trim()).filter(Boolean);
const examples = fs.readdirSync(path.join(PACKAGE, 'examples')).map((name) => fs.readFileSync(path.join(PACKAGE, 'examples', name), 'utf8'));
const blocks = (language: string) => [...fs.readFileSync(path.join(PACKAGE, 'README.md'), 'utf8').matchAll(new RegExp('```' + language + '\\n(.*?)```', 'gs'))].map((match) => match[1]!);

test("the README's links name the tag of this version, as the changelog's newest heading says", () => {
  // The heading pairs the two packages' versions: "## 0.1.0a7 (Python), 0.1.0-alpha.5 (npm)".
  const changes = fs.readFileSync(path.join(CLIENT, 'CHANGELOG.md'), 'utf8');
  const [, python, npm] = /^## (\S+) \(Python\), (\S+) \(npm\)$/m.exec(changes) ?? [];
  const version = (JSON.parse(fs.readFileSync(path.join(PACKAGE, 'package.json'), 'utf8')) as { version: string }).version;
  assert.equal(npm, version, "the changelog's newest heading names another npm version than package.json");
  const tags = [...fs.readFileSync(path.join(PACKAGE, 'README.md'), 'utf8').matchAll(/blindapi-client\/(?:tree|blob)\/(v[^/)\]\s]+)/g)].map((match) => match[1]);
  assert.ok(tags.length > 0);
  assert.deepEqual([...new Set(tags)], [`v${python}`]);
});

test('every block of the README is a stretch of the examples', () => {
  const sources = examples.map((example) => lines(example).join('\n'));
  const shownBlocks = blocks('ts');
  assert.ok(shownBlocks.length >= 9);
  for (const block of shownBlocks) {
    assert.ok(sources.some((source) => source.includes(lines(block).join('\n'))), `this block of the README is in no example:\n${block}`);
  }
});

test('the examples name the one made-up address, and the stretches the site lifts are there', () => {
  for (const example of examples) {
    const addresses = new Set(example.match(/https?:\/\/[^\s"')]+/g) ?? []);
    for (const address of addresses) assert.ok(['https://api.example', 'https://parcelly.example/signin'].includes(address), address);
    assert.ok(!example.includes('npm install'));
  }
  const docs = fs.readFileSync(path.join(PACKAGE, 'examples/docs.ts'), 'utf8');
  for (const stretch of [
    "const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console });", // logs
    'const signed = await client.signIn();', // signIn
    'await client.signIn({ onOffer: show });', // signInShown
    "await client.device.setUp({ models: ['scribe'] });", // setUp
    "{ sites: { parcelly: ['parcelly.example'] } },", // vault
    "const task = client.scribe.task('Sign in to my Parcelly account.', vault, { session });", // task
    'step = await task.step(await browser.snapshot(), { look });', // loop
    "for (const refused of step.heldBack) console.log('held back:', refused.action, '-', refused.why);", // step
    "const client = new BlindAPI({ baseUrl: 'https://api.example', fetch: send });", // transport
    "await client.device.setUp({ models: ['tacet'] });", // textSetUp
    'const found = await client.tacet.find(text, {', // text
    'console.log(found.redacted);', // redact
    "await client.device.setUp({ models: ['heron'] });", // entitiesSetUp
    'const found = await client.heron.find(text);', // entities
  ]) {
    assert.ok(docs.includes(stretch), stretch);
  }
});
