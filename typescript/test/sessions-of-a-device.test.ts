// A device asks after its session through the device of each kind of model, since each asks on
// its own keys: first the model whose request opened it, then the others. Taken from the source
// and run with stub devices, as a service of several devices answers each kind of model on its own
// keys. And with the library itself, that any session of the device's is followed and ended.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
import path from 'node:path';
import { test } from 'node:test';

import { BlindAPI, MemoryStore } from 'blindapi';
import type { Session as ClientSession } from 'blindapi';

import { FakeService } from './fake-service.ts';
import { CLIENT, E2E, PACKAGE } from './support.ts';

const MODELS = ['scribe', 'tacet', 'tacet-fast', 'heron', 'heron-fast', 'cascade', 'cascade-fast', 'amber'];
const code = stripTypeScriptTypes(fs.readFileSync(path.join(PACKAGE, 'src/sessions.ts'), 'utf8').replace(/^import .*$/gm, '').replace(/^export /gm, ''));
const { Sessions, Session } = Function('MODELS', `${code}\nreturn { Sessions, Session }`)(MODELS) as {
  Sessions: new (devices: unknown) => { openedBy: string; opened: unknown; current(): Promise<{ id: string } | undefined>; end(): Promise<void>; endWhatWasOpened(): Promise<void> };
  Session: new (json: string) => unknown;
};

const SESSION = JSON.stringify({ id: 'a-made-up-session', state: 'ready', model: 'tacet', release: 'tacet-1', reason: null, estimate: null, created_at: '2026-01-01T00:00:00Z', ready_at: null, idle_ends_at: null, ended_at: null, bundle: 'its-bundle' });

/** Devices whose calls are noted by model, where only Tacet's keys have the session open. */
function devices() {
  const calls: string[] = [];
  const open = { now: true };
  const run = async (model: string, work: (device: unknown) => Promise<unknown>) =>
    work({
      currentSession: async () => (calls.push(`current ${model}`), model === 'tacet' && open.now ? SESSION : undefined),
      // (Whichever device is asked: whose a session is, the library knows.)
      end: async (json: string) => {
        calls.push(`end ${(JSON.parse(json) as { id: string }).id}`);
        open.now = false;
      },
      sessionNow: async () => (calls.push(`now ${model}`), 'a-made-up-session'),
    });
  return { calls, open, stub: { run, log: { say() {} } } };
}

test("a session another kind of model's request opened is found through that model's device, and ended", async () => {
  const { calls, open, stub } = devices();
  const sessions = new Sessions(stub);
  // A Tacet request opened it: asked after through Tacet's device first, and ended there.
  sessions.openedBy = 'tacet';
  sessions.opened = new Session(SESSION);
  assert.equal((await sessions.current())?.id, 'a-made-up-session');
  assert.deepEqual(calls, ['current tacet']);
  calls.length = 0;
  await sessions.endWhatWasOpened();
  assert.deepEqual([calls, open.now, sessions.opened], [['current tacet', 'now tacet', 'end a-made-up-session'], false, undefined]);
  // Asked after from another model's side, it is still found: each model's device in turn.
  const other = devices();
  const asked = new Sessions(other.stub);
  assert.equal((await asked.current())?.id, 'a-made-up-session');
  assert.deepEqual(other.calls, ['current scribe', 'current tacet']);
});

test('a session found through another model than the one that opened it is ended', async () => {
  const { calls, open, stub } = devices();
  const sessions = new Sessions(stub);
  // Opened by a Scribe request as far as the client knows, but found on Tacet's keys.
  sessions.openedBy = 'scribe';
  const found = await sessions.current();
  assert.equal(found?.id, 'a-made-up-session');
  calls.length = 0;
  await sessions.end();
  assert.deepEqual(calls.filter((call) => call.startsWith('end')), ['end a-made-up-session']);
  assert.equal(open.now, false);
});

test("any session of the device's is followed and ended, whichever kind of model it is with, however it was heard of, and after a key change", async () => {
  const service = new FakeService(fs.readFileSync(path.join(E2E, 'params.txt'), 'utf8'), undefined, fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin')));
  service.also = ['tacet'];
  service.files = { tacet: fs.readFileSync(path.join(CLIENT, 'text/tests/fixtures/client-model.bin')) };
  // A session a bundle, as the service has them.
  service.rewrite = (body) => {
    if ('revision' in body && 'state' in body) body.id = `on-${body.bundle}`;
  };
  const asked: string[] = [];
  const fetch: typeof globalThis.fetch = async (input, init) => {
    asked.push(`${init?.method ?? 'GET'} ${new URL(String(input)).pathname.replace('/api/blindapi/', '')}`);
    return service.fetch(input, init);
  };
  const ended = () => asked.filter((call) => call.endsWith('/end/')).map((call) => call.split('/')[1]);
  const store = new MemoryStore();
  const heard: ClientSession[] = [];
  const client = (options = {}) => new BlindAPI({ baseUrl: service.base, token: 'a-made-up-token-4f1c9a', store, fetch, ...options });
  const one = client({ onSession: (session: ClientSession) => void heard.push(session) });
  await one.device.setUp({ models: ['tacet'] });
  const first = await one.tacet.session();
  // Heard of through the callback alone, by a client that never opened one: a program that gave up waiting.
  await client().sessions.end(heard[0]!);
  assert.deepEqual(ended(), [first.id]);
  // The key is renewed, which the package does on a device object of its own.
  const count = store.names().find((name) => name.startsWith('count-spans-'))!;
  await store.put(count, Buffer.from(JSON.stringify({ ...JSON.parse(Buffer.from((await store.get(count))!).toString()), pages: 7500 })));
  assert.equal(await one.device.renew({ model: 'tacet' }), true);
  const next = `on-${service.current!.id}`;
  assert.notEqual(next, first.id);
  for (const through of [one, client()]) {
    asked.length = 0;
    // Followed, it is the session that took its place, and that one can be followed in its turn.
    const now = await through.sessions.follow(first);
    assert.equal(now.id, next);
    assert.equal((await through.sessions.follow(now)).id, next);
    // Ended, either way, it is the one that is open that ends.
    await through.sessions.end(first);
    await through.sessions.end(now);
    assert.deepEqual(ended(), [next, next]);
  }
  await one.close();
});
