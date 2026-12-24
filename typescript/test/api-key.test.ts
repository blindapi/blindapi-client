// An API key made in the app signs a program's calls as a device's sign-in does, with no
// service behind it: which one is used, what a key the service refuses throws, that the key
// shows nowhere and signing out leaves it and the folder alone, and that a page takes none.
// Telling a key from a sign-in, and the words of a refused key, are the library's.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { inspect } from 'node:util';

import { ApiKeyError, BlindAPI, NotSignedInError, UnusableError } from 'blindapi';
import type { BlindAPIOptions } from 'blindapi';

import * as docs from '../examples/docs.ts';

// Made up: no service gave these out.
// Keys have the documented form: the prefix and 49 letters and digits.
const KEY = 'blindapi_key_madeUp0123456789madeUp0123456789madeUp0123456789x';
const PASSED = 'blindapi_key_passed0123456789passed0123456789passed0123456789p';
const TOKEN = 'blindapi_madeUpDeviceToken';
const BASE = 'http://127.0.0.1:9';
const USAGE = { totals: { pages: 0, ciphertexts: 0, compute_seconds: 0 }, pages: [] };

/** A service that gives every request the same answer, and what each request was signed with. */
function canned(status = 200, body: unknown = USAGE): { signed: string[]; fetch: typeof fetch } {
  const signed: string[] = [];
  const answer: typeof fetch = async (_input, init) => {
    signed.push((new Headers(init?.headers).get('authorization') ?? '').replace(/^Bearer /, ''));
    return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
  };
  return { signed, fetch: answer };
}

function folder(): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'blindapi-key-'));
}

/** The environment as the test sets it, put back afterwards. */
function environment(t: { after(done: () => void): void }, set: Record<string, string | undefined>): void {
  const before = Object.fromEntries(Object.keys(set).map((name) => [name, process.env[name]]));
  const put = (values: Record<string, string | undefined>) => {
    for (const [name, value] of Object.entries(values)) {
      if (value === undefined) delete process.env[name];
      else process.env[name] = value;
    }
  };
  put(set);
  t.after(() => put(before));
}

test('what the program passes comes first, then the API key, then the token', async (t) => {
  environment(t, { BLINDAPI_API_KEY: undefined, BLINDAPI_TOKEN: 'from-the-environment' });
  const { signed, fetch } = canned();
  const home = folder();
  const signedWith = async (given: Partial<BlindAPIOptions> = {}) => {
    await new BlindAPI({ baseUrl: BASE, home, fetch, ...given }).usage();
    return signed.at(-1);
  };
  assert.equal(await signedWith(), 'from-the-environment');
  process.env.BLINDAPI_API_KEY = KEY;
  assert.equal(await signedWith(), KEY);
  assert.equal(await signedWith({ token: TOKEN }), TOKEN);
  assert.equal(await signedWith({ apiKey: PASSED }), PASSED);
  assert.throws(() => new BlindAPI({ baseUrl: BASE, home, apiKey: KEY, token: TOKEN }), (error: Error) => error instanceof UnusableError && /not both/.test(error.message));
  // The README's own lines. (A key is checked before it is installed, at the first look.)
  const documented = docs.apiKey();
  assert.equal(documented.token, undefined);
  assert.ok(await documented.isSignedIn());
  assert.equal(documented.token, KEY);
});

test('a credential given empty or not as a key is an error, and never one from somewhere else', async (t) => {
  environment(t, { BLINDAPI_API_KEY: KEY, BLINDAPI_TOKEN: 'from-the-environment' });
  const { signed, fetch } = canned();
  const home = folder();
  fs.writeFileSync(path.join(home, 'account.json'), JSON.stringify({ backend: BASE, token: TOKEN }));
  const make = (given: Partial<BlindAPIOptions>) => new BlindAPI({ baseUrl: BASE, home, fetch, ...given });
  // Empty, as from a secret that was not set: refused here, whatever the environment holds.
  for (const given of [{ apiKey: '' }, { apiKey: '  ' }, { token: '' }, { apiKey: '', token: TOKEN }, { apiKey: KEY, token: '' }]) {
    assert.throws(() => make(given), (error: Error) => error instanceof UnusableError && /empty/.test(error.message), JSON.stringify(given));
  }
  // Spaces around one, and a variable that is set but empty, are mistakes too.
  for (const given of [{ apiKey: ` ${KEY}` }, { token: `${TOKEN} ` }]) {
    assert.throws(() => make(given), (error: Error) => error instanceof UnusableError && /spaces/.test(error.message) && !error.message.includes(KEY), JSON.stringify(given));
  }
  process.env.BLINDAPI_API_KEY = '';
  assert.throws(() => make({}), (error: Error) => error instanceof UnusableError && /BLINDAPI_API_KEY is set but empty/.test(error.message));
  delete process.env.BLINDAPI_API_KEY;
  process.env.BLINDAPI_TOKEN = ' ';
  assert.throws(() => make({}), (error: Error) => error instanceof UnusableError && /BLINDAPI_TOKEN is set but empty/.test(error.message));
  process.env.BLINDAPI_TOKEN = 'from-the-environment';
  process.env.BLINDAPI_API_KEY = KEY;
  // A key that does not start as a key does, passed or in the environment: refused before
  // anything is asked, without its words.
  const typo = 'blindapi_kye_madeUp0123456789';
  const cut = 'blindapi_key_madeUp01';
  const clients: [BlindAPI, RegExp][] = [
    [make({ apiKey: typo }), /not one made in the app/],
    [make({ apiKey: cut }), /not whole/],
    [make({ token: cut }), /not whole/],
    [((process.env.BLINDAPI_API_KEY = typo), make({})), /not one made in the app/],
  ];
  for (const [client, why] of clients) {
    const refused = await client.usage().catch((error: Error) => error);
    assert.ok(refused instanceof UnusableError && why.test(refused.message) && !refused.message.includes(typo) && !refused.message.includes(cut), String(refused));
    await assert.rejects(client.signOut(), UnusableError);
  }
  assert.deepEqual(signed, []);
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(home, 'account.json'), 'utf8')), { backend: BASE, token: TOKEN });
});

test('a key the service refuses says where a new one comes from', async () => {
  const refusals: [unknown, string][] = [
    [{ code: 'signed_out', reason: 'revoked' }, 'revoked'],
    [{ code: 'signed_out', reason: 'expired' }, 'run out'],
    [{ code: 'not_signed_in' }, 'copied whole'],
  ];
  for (const [body, words] of refusals) {
    const refused = await new BlindAPI({ baseUrl: BASE, home: folder(), apiKey: KEY, fetch: canned(401, body).fetch }).usage().catch((error: Error) => error);
    assert.ok(refused instanceof ApiKeyError && refused instanceof NotSignedInError, String(refused));
    const text = `${refused.message} ${inspect(refused)}`;
    assert.ok(text.includes(words) && text.includes('https://app.blindapi.ai') && !text.includes('sign in again') && !text.includes(KEY), text);
    // A device's sign-in with the same answer is told to sign in again.
    const signedOut = await new BlindAPI({ baseUrl: BASE, home: folder(), token: TOKEN, fetch: canned(401, body).fetch }).usage().catch((error: Error) => error);
    assert.ok(signedOut instanceof NotSignedInError && !(signedOut instanceof ApiKeyError) && signedOut.message.includes('sign in again'), String(signedOut));
  }
});

test('a key shows nowhere, and signing out leaves it and the folder alone', async () => {
  const lines: string[] = [];
  const keep = (...said: unknown[]) => void lines.push(said.map(String).join(' '));
  const logger = { debug: keep, info: keep, warn: keep, error: keep };
  const { signed, fetch } = canned();
  const home = folder();
  // The folder keeps a device's sign-in from before.
  fs.writeFileSync(path.join(home, 'account.json'), JSON.stringify({ backend: BASE, token: TOKEN }));
  const client = new BlindAPI({ baseUrl: BASE, home, apiKey: KEY, fetch, logger, logLevel: 'debug' });
  await client.usage();
  assert.deepEqual(signed, [KEY]);
  assert.ok(lines.length > 0 && !lines.some((line) => line.includes(KEY)), lines.join('\n'));
  assert.ok(!inspect(client, { depth: 6 }).includes(KEY));
  await client.signOut();
  // Nothing was asked of the service: the key stays valid for other programs.
  assert.deepEqual([signed, client.signedIn], [[KEY], false]);
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(home, 'account.json'), 'utf8')), { backend: BASE, token: TOKEN });
  // A device's sign-in is ended and forgotten as before.
  const device = new BlindAPI({ baseUrl: BASE, home, fetch });
  await device.signOut();
  assert.deepEqual(signed, [KEY, TOKEN]);
  assert.ok(!fs.existsSync(path.join(home, 'account.json')));
});

test("signing out a key twice touches nothing, and a sign-in after it is a device's as any other", async () => {
  const { signed, fetch: usage } = canned();
  const home = folder();
  fs.writeFileSync(path.join(home, 'account.json'), JSON.stringify({ backend: BASE, token: TOKEN }));
  const signing: typeof fetch = async (input, init) => {
    const route = String(input);
    if (route.endsWith('/device/start/')) {
      return new Response(JSON.stringify({ device_code: 'a-made-up-secret', user_code: 'ABCD-EFGH', verification_uri: `${BASE}/d/`, verification_uri_complete: `${BASE}/d/?code=ABCD-EFGH`, expires_in: 600, interval: 1 }));
    }
    if (route.endsWith('/device/token/')) return new Response(JSON.stringify({ token: 'blindapi_madeUpSignedInToken', account: 'someone@example.com', expires_at: '2027-01-01T00:00:00Z' }));
    return usage(input, init);
  };
  const client = new BlindAPI({ baseUrl: BASE, home, apiKey: KEY, fetch: signing });
  await client.usage();
  await client.signOut();
  await client.signOut();
  assert.deepEqual(signed, [KEY]);
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(home, 'account.json'), 'utf8')), { backend: BASE, token: TOKEN });
  await client.signIn({ onOffer: () => undefined });
  assert.equal(client.token, 'blindapi_madeUpSignedInToken');
});
