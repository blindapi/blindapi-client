// Keys the service no longer has (the Rust library's `sdk/src/gone.rs` has the rules, and
// `sdk/tests/keys_gone.rs` holds it to them), reached through this package's own calls: a
// request goes through all the same, on new keys of a new secret key, the caller hears why
// before they are made, and a service that goes on saying so gets them a few times and no more.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';

import { BlindAPI, MemoryStore, NotSetUpError, RefusedError } from 'blindapi';
import type { SetupProgress } from 'blindapi';

import { FakeService } from './fake-service.ts';
import { CLIENT, E2E, answering, fixturePages, vaultOf } from './support.ts';

const PARAMS = fs.readFileSync(path.join(E2E, 'params.txt'), 'utf8');
const FORMS = fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin'));
const PAGE = fixturePages().get('signin-5-0')!;
const SESSION = 'POST /api/blindapi/sessions/';

async function used() {
  const service = new FakeService(PARAMS, undefined, FORMS);
  const store = new MemoryStore();
  const told: SetupProgress[] = [];
  const client = () => new BlindAPI({ baseUrl: service.base, token: 'a-test-token-c41f9e0b72', store, fetch: service.fetch, onSetUp: (progress) => void told.push(progress) });
  await client().device.setUp({ models: ['scribe'] });
  const key = async () => Buffer.from((await store.get(store.names().find((name) => name.startsWith('secret-'))!))!).toString('base64');
  return { service, store, client, told, key };
}

test('a request whose keys are gone makes and sends new ones, and says why first', async () => {
  const { service, store, client, told, key } = await used();
  told.length = 0;
  const old = await key();
  service.dropKeys('expired');
  const mark = service.log.length;
  await answering(service, store, [PAGE], PARAMS);
  const step = await client().scribe.task(PAGE.task, vaultOf(PAGE), { wholePage: true }).step(PAGE.snapshot, { facts: PAGE.facts });
  assert.equal(step.kind, 'act');
  // The reason, in the library's words, before anything was made.
  const stages = told.map((progress) => progress.stage);
  const why = stages.indexOf('key_retired');
  assert.ok(why >= 0 && stages.slice(0, why).every((stage) => stage === 'release'), stages.join());
  assert.match(told[why]!.line, /^The service has deleted this device's keys, which it keeps for a limited time\./);
  assert.ok(stages.indexOf('uploading') > why && stages.includes('ready'), stages.join());
  assert.notEqual(await key(), old);
  // The session was refused, one bundle was sent, and the session was asked for once more.
  const calls = service.since(mark).filter((call) => call === SESSION || call.endsWith('/complete/'));
  assert.deepEqual(calls, [SESSION, 'POST /api/blindapi/bundles/*/complete/', SESSION]);
});

test('two requests that find the keys gone send them once', async () => {
  const { service, client } = await used();
  service.dropKeys('deleted');
  const mark = service.log.length;
  const one = client();
  await Promise.all([one.scribe.session(), one.scribe.session()]);
  assert.equal(service.since(mark).filter((call) => call.endsWith('/complete/')).length, 1);
});

test('a service that always says the keys are gone gets them three times and no more', async () => {
  const { service, client, key } = await used();
  service.alwaysGone = true;
  for (let time = 0; time < 3; time++) {
    await assert.rejects(client().scribe.session(), (failure) => failure instanceof RefusedError && failure.code === 'no_bundle');
  }
  const [last, mark] = [await key(), service.log.length];
  for (let time = 0; time < 2; time++) await assert.rejects(client().scribe.session(), (failure: Error) => failure instanceof NotSetUpError && /3 times in the last 30 days/.test(failure.message));
  assert.ok(!service.since(mark).some((call) => call.startsWith('PUT ') || call.endsWith('/complete/')));
  assert.equal(await key(), last);
});

test('a task whose session is over by now asks for a new one, once', async () => {
  const { service, store, client } = await used();
  await answering(service, store, [PAGE], PARAMS);
  const step = (options = {}) => client().scribe.task(PAGE.task, vaultOf(PAGE), { wholePage: true, ...options }).step(PAGE.snapshot, { facts: PAGE.facts });
  service.sessionsOver = 1;
  let mark = service.log.length;
  assert.equal((await step()).kind, 'act');
  assert.equal(service.since(mark).filter((call) => call === SESSION).length, 2);
  // The second time, and a session of the caller's own, are the caller's to hear about.
  const over = (failure: unknown) => failure instanceof RefusedError && failure.code === 'session_not_ready';
  service.sessionsOver = 2;
  await assert.rejects(step(), over);
  const session = await client().scribe.session();
  service.sessionsOver = 1;
  mark = service.log.length;
  await assert.rejects(step({ session }), over);
  assert.equal(service.since(mark).filter((call) => call === SESSION).length, 0);
});
