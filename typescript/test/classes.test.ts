// One secret key for a class of model, held by this package
// against a service that does the opposite of what the protocol says: what the Rust
// library's `sdk/tests/classes.rs` holds its own device to. The keys themselves are the
// module's (the Rust library), which seals and opens for one class alone; the names a
// device keeps its keys under, the release it takes and the bundle it sends are this
// package's, and are held here.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';

import { BlindAPI, MemoryStore, ReleaseError, UnusableError } from 'blindapi';
import type { SetupProgress } from 'blindapi';

import { FakeService } from './fake-service.ts';
import { CLIENT, E2E, PACKAGE, fixturePages, fixtureTexts } from './support.ts';

// Made up: no service gave this out.
const TOKEN = 'a-made-up-token-4f1c9a';
const PARAMS = fs.readFileSync(path.join(E2E, 'params.txt'), 'utf8');
const FORMS = fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin'));
const TEXTS = fs.readFileSync(path.join(CLIENT, 'text/tests/fixtures/client-model.bin'));

function made() {
  const service = new FakeService(PARAMS, undefined, FORMS);
  service.also = ['tacet'];
  const store = new MemoryStore();
  const client = () => new BlindAPI({ baseUrl: service.base, token: TOKEN, store, fetch: service.fetch });
  return { service, store, client };
}

const secrets = (store: MemoryStore) => store.names().filter((name) => name.startsWith('secret-'));

test('a model of another class has a secret key of its own, whatever the service keeps apart', async () => {
  const { service, store, client } = made();
  await client().device.setUp({ models: ['scribe'] });
  const forms = secrets(store);
  assert.equal(forms.length, 1);
  assert.match(forms[0]!, /^secret-actions-[0-9a-f]{64}\.bin$/);
  const formsBundle = service.current!.id;
  // The text model: another class. This service hands the form model's bundle to whoever
  // asks for a class's; the device knows its own bundles by the ids it noted for each
  // class, takes that one for nothing, and makes a key and a bundle of the class's own.
  const told: SetupProgress[] = [];
  await client().device.setUp({ models: ['tacet'], onProgress: (progress) => void told.push(progress) });
  const stages = told.map((progress) => progress.stage);
  assert.ok(stages.includes('secret_made') && stages.includes('uploading'), stages.join());
  assert.notEqual(service.current!.id, formsBundle);
  const kept = secrets(store);
  assert.equal(kept.length, 2);
  assert.ok(kept.some((name) => name.startsWith('secret-spans-')));
  const [first, second] = [await store.get(kept[0]!), await store.get(kept[1]!)];
  assert.notDeepEqual([...first!.subarray(0, 64)], [...second!.subarray(0, 64)], "a class's key is its own, not another's under a new name");
  // Each class's note of its bundle is its own.
  for (const name of ['actions-upload.json', 'spans-upload.json']) assert.ok(store.names().includes(name), name);
  // A bundle was registered for its class each time, as the library has the classes.
  assert.ok(service.registered.some((body) => body.class === 'actions' && body.model === 'scribe'));
  assert.ok(service.registered.some((body) => body.class === 'spans' && body.model === 'tacet'));
});

test('a service that lies about a class changes no key', async () => {
  const { service, store, client } = made();
  await client().device.setUp({ models: ['scribe'] });
  const before = store.names().join(' ');
  const refusedFor = async (model: string) => {
    const mark = service.log.length;
    const thrown = await client().device.setUp({ models: [model] }).then(
      () => assert.fail('a release that lies was taken'),
      (failure: unknown) => failure,
    );
    // One question was asked; nothing was fetched, made or kept.
    assert.deepEqual(service.since(mark), ['GET /api/blindapi/release/']);
    assert.equal(store.names().join(' '), before);
    return thrown as Error;
  };
  // The text model's release says its keys are the form model's class, which would have
  // the device send texts under the key that guards pages.
  service.classStated = 'actions';
  let thrown = await refusedFor('tacet');
  assert.ok(thrown instanceof ReleaseError && thrown.message.includes('`actions`') && thrown.message.includes('`spans`'), String(thrown));
  service.classStated = 'spans';
  assert.ok((await refusedFor('scribe')) instanceof ReleaseError);
  service.classStated = undefined;
  // Asked for the text model, the service answers with the form model's release.
  service.releaseOf = 'scribe';
  thrown = await refusedFor('tacet');
  assert.ok(thrown instanceof ReleaseError && thrown.message.includes('not the model that was asked for'), String(thrown));
});

test('a class\'s keys seal and open for that class alone', async () => {
  // The module itself (the Rust library): what the package's own steps call.
  const wasm = await import('../wasm/blindapi_wasm.js');
  await wasm.default({ module_or_path: fs.readFileSync(path.join(PACKAGE, 'wasm/blindapi_wasm_bg.wasm')) });
  const secret = wasm.freshSecret(PARAMS);
  const page = fixturePages().get('signin-5-0')!;
  // The fixture's saved login belongs to the host its page came from.
  const host = new URL(/Page URL:\s*(\S+)/.exec(page.snapshot)![1]!).hostname;
  const vault = JSON.stringify({ values: page.vault, sites: { [page.site]: [host] } });
  // A page under the form model's keys is read and sealed; under keys said to be the text
  // model's, with the very same secret key, nothing is sealed.
  const forms = new wasm.Keys('scribe', PARAMS, FORMS, secret);
  assert.ok(new wasm.Task(forms, page.task, vault, true).read(page.snapshot)?.length);
  const asTexts = new wasm.Keys('tacet', PARAMS, FORMS, secret);
  assert.throws(() => new wasm.Task(asTexts, page.task, vault, true).read(page.snapshot), /`actions`.*`spans`/s);
  // And a text under keys said to be the form model's.
  const said = fixtureTexts()[2]!.text;
  const texts = new wasm.Keys('tacet', PARAMS, TEXTS, secret);
  assert.ok(new wasm.TextTask(texts, said).next()?.length);
  const asForms = new wasm.Keys('scribe', PARAMS, TEXTS, secret);
  assert.throws(() => new wasm.TextTask(asForms, said).next(), /`spans`.*`actions`/s);
  // A model the library does not know has no class, so no key, no name for one and no bundle.
  assert.throws(() => new wasm.Keys('skim', PARAMS, FORMS, secret), /knows no model called skim/);
  assert.throws(() => wasm.secretName('skim', PARAMS), /skim/);
  assert.deepEqual([wasm.classOf('scribe'), wasm.classOf('tacet'), wasm.classOf('heron'), wasm.classOf('amber')], ['actions', 'spans', 'spans', 'embeddings']);
  // The table is the library's: the fast one of a job is a model of its own name in the
  // accurate one's class, so it has that class's key and no other.
  assert.deepEqual(wasm.knownModels(), ['scribe', 'tacet', 'tacet-fast', 'heron', 'heron-fast', 'cascade', 'cascade-fast', 'amber']);
  assert.deepEqual([wasm.classOf('tacet-fast'), wasm.classOf('heron-fast'), wasm.classOf('cascade-fast')], ['spans', 'spans', 'spans']);
  assert.equal(wasm.secretName('tacet-fast', PARAMS), wasm.secretName('heron', PARAMS));
});

test('Tacet, Heron and Cascade share one key, and the one Cascade had of its own is put away', async () => {
  const { service, store, client } = made();
  service.also = ['tacet', 'heron', 'cascade'];
  service.files = { tacet: TEXTS, heron: TEXTS, cascade: fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/encoder/p64/client-model.bin')) };
  await client().device.setUp({ models: ['tacet'] });
  const [spans] = secrets(store);
  assert.match(spans!, /^secret-spans-/);
  // As a device of an earlier version left it, that had been set up for Cascade: another key,
  // under a class there is no more, with the note of its bundle.
  const former = spans!.replace('spans', 'vectors');
  await store.putNew(former, (await store.get(spans!))!.reverse());
  const note = JSON.parse(Buffer.from((await store.get('spans-upload.json'))!).toString());
  await store.put('vectors-upload.json', Buffer.from(JSON.stringify({ ...note, bundle: 'the-one-before' })));
  const sent = service.registered.length;
  for (const model of ['heron', 'cascade']) await client().device.setUp({ models: [model] });
  assert.equal(service.registered.length, sent, 'one upload serves all three');
  assert.deepEqual(secrets(store), [spans]);
  assert.ok(!store.names().some((name) => name.startsWith('vectors-')), store.names().join());
});

test('a device from before keys belonged to a class gives its one key to one class', async () => {
  const { store, client } = made();
  await client().device.setUp({ models: ['scribe'] });
  // As an earlier version of the library left it: one key for the parameters, and the note
  // of its one bundle under the plain name.
  const [name] = secrets(store);
  const secret = (await store.get(name!))!;
  const plain = name!.replace('secret-actions-', 'secret-');
  await store.remove(name!);
  await store.putNew(plain, secret);
  await store.put('upload.json', (await store.get('actions-upload.json'))!);
  await store.remove('actions-upload.json');
  // It had been set up for the text model too, on that one key: its note of that release.
  const note = Buffer.from((await store.get('scribe-release.json'))!).toString().replaceAll('scribe', 'tacet');
  await store.put('tacet-release.json', Buffer.from(note));
  // The text model comes first to that device: the key is the form model's, whoever asks,
  // so the text model makes its own.
  const told: SetupProgress[] = [];
  await client().device.setUp({ models: ['tacet'], onProgress: (progress) => void told.push(progress) });
  assert.ok(told.some((progress) => progress.stage === 'secret_made'));
  assert.deepEqual([...(await store.get(name!))!.subarray(0, 64)], [...secret.subarray(0, 64)]);
  assert.ok(!store.names().includes(plain) && !store.names().includes('upload.json'));
  assert.ok(store.names().includes('actions-upload.json') && store.names().includes('spans-upload.json'));
  assert.equal(secrets(store).length, 2);
  // A model the library does not know is refused before anything is asked.
  await assert.rejects(client().device.setUp({ models: ['skim'] }), UnusableError);
});
