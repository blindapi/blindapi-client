// A store of the program's own in Node's folder's place. Sealing, binding a thing to its name
// and every change made in one step with `compareAndSet` are the Rust library's
// (`sdk/src/own.rs` holds them to their rules); what is held here is that the package's calls
// go through it: what the store gets is sealed, two clients on one store are one device, the
// kept sign-in is sealed too, and a store or key that can't serve is refused.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';

import { BlindAPI, FolderStore, MemoryStore, StoreError, UnusableError } from 'blindapi';
import type { OwnStore } from 'blindapi';

import { FakeService } from './fake-service.ts';
import { CLIENT, E2E, scratch } from './support.ts';

// Made up: no service or store gave these out.
const TOKEN = 'a-made-up-token-4f1c9a';
const KEY = 'ab'.repeat(32);
const OTHER = 'cd'.repeat(32);
const PARAMS = fs.readFileSync(path.join(E2E, 'params.txt'), 'utf8');
const FORMS = fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin'));
const SEALED = 'blindapi-sealed-1:';

/** A store of the program's own in memory, counting its compare-and-sets. */
class Kept implements OwnStore {
  readonly things = new Map<string, Uint8Array>();
  swaps = 0;

  async get(name: string): Promise<Uint8Array | undefined> {
    return this.things.get(name)?.slice();
  }

  async put(name: string, value: Uint8Array): Promise<void> {
    this.things.set(name, value.slice());
  }

  async remove(name: string): Promise<void> {
    this.things.delete(name);
  }

  async compareAndSet(name: string, expected: Uint8Array | undefined, value: Uint8Array): Promise<boolean> {
    this.swaps += 1;
    const now = this.things.get(name);
    if (now === undefined ? expected !== undefined : expected === undefined || Buffer.compare(now, expected) !== 0) return false;
    this.things.set(name, value.slice());
    return true;
  }

  sealed(): boolean {
    return [...this.things.values()].every((value) => Buffer.from(value.subarray(0, SEALED.length)).toString() === SEALED);
  }
}

const secrets = (store: Kept) => [...store.things.keys()].filter((name) => name.startsWith('secret-'));

test("everything a device keeps in the program's store is sealed, and two clients on it are one device", async () => {
  const service = new FakeService(PARAMS, undefined, FORMS);
  const store = new Kept();
  const client = (storeKey = KEY) => new BlindAPI({ baseUrl: service.base, token: TOKEN, store, storeKey, fetch: service.fetch });
  await client().device.setUp({ models: ['scribe'] });
  const made = secrets(store);
  assert.equal(made.length, 1, [...store.things.keys()].join());
  assert.ok(store.sealed(), [...store.things.keys()].join());
  assert.ok(store.swaps > 0, 'what is changed in one step goes through compareAndSet');
  // A second client on the same store and key finds the same device: no second secret key.
  const key = store.things.get(made[0]!);
  await client().device.setUp({ models: ['scribe'] });
  assert.deepEqual([secrets(store), store.things.get(made[0]!)], [made, key]);
  // Under another store key nothing opens, and nothing is made in its place.
  const refused = await client(OTHER)
    .device.setUp({ models: ['scribe'] })
    .catch((error: Error) => error);
  assert.ok(refused instanceof StoreError && /not sealed with this store key/.test(refused.message), String(refused));
  assert.deepEqual(secrets(store), made);
});

test("a client on the program's store keeps no sign-in there", async () => {
  const base = 'http://127.0.0.1:9';
  const store = new Kept();
  const signing: typeof fetch = async (input) =>
    String(input).endsWith('/device/start/')
      ? new Response(JSON.stringify({ device_code: 'a-made-up-secret', user_code: 'ABCD-EFGH', verification_uri: `${base}/d/`, verification_uri_complete: `${base}/d/?code=ABCD-EFGH`, expires_in: 600, interval: 1 }))
      : new Response(JSON.stringify({ token: TOKEN, account: 'someone@example.com', expires_at: '2027-01-01T00:00:00Z' }));
  const client = new BlindAPI({ baseUrl: base, store, storeKey: KEY, fetch: signing });
  await client.signIn({ onOffer: () => undefined });
  // Signed in for as long as it lives; nothing of it in the store, and no other client finds it.
  assert.equal(client.token, TOKEN);
  assert.equal(store.things.size, 0);
  assert.equal(await new BlindAPI({ baseUrl: base, store, storeKey: KEY }).isSignedIn(), false);
});

test('a store without compareAndSet, without a store key or with one that is none is refused', async (t) => {
  const before = process.env.BLINDAPI_STORE_KEY;
  delete process.env.BLINDAPI_STORE_KEY;
  t.after(() => (before === undefined ? delete process.env.BLINDAPI_STORE_KEY : (process.env.BLINDAPI_STORE_KEY = before)));
  const base = 'http://127.0.0.1:9';
  const kept = new Kept();
  const partial = { get: kept.get.bind(kept), put: kept.put.bind(kept), remove: kept.remove.bind(kept) } as unknown as OwnStore;
  assert.throws(() => new BlindAPI({ baseUrl: base, store: partial, storeKey: KEY }), (error: Error) => error instanceof TypeError && /compareAndSet/.test(error.message));
  assert.throws(() => new BlindAPI({ baseUrl: base, store: new Kept() }), (error: Error) => error instanceof UnusableError && /BLINDAPI_STORE_KEY/.test(error.message));
  assert.throws(() => new BlindAPI({ baseUrl: base, store: new Kept(), storeKey: KEY, home: os.tmpdir() }), UnusableError);
  process.env.BLINDAPI_STORE_KEY = KEY;
  assert.ok(new BlindAPI({ baseUrl: base, store: new Kept() }));
  // A key that is none: refused at the first call, without its words, and nothing is kept.
  const store = new Kept();
  const wrong = 'not a key, just words of the program';
  const refused = await new BlindAPI({ baseUrl: base, store, storeKey: wrong, token: TOKEN })
    .usage()
    .catch((error: Error) => error);
  assert.ok(refused instanceof UnusableError && /32 bytes/.test(refused.message) && !refused.message.includes(wrong), String(refused));
  assert.equal(store.things.size, 0);
  // The package's own stores take no key and seal nothing: a folder, or memory.
  const service = new FakeService(PARAMS, undefined, FORMS);
  const memory = new MemoryStore();
  await new BlindAPI({ baseUrl: service.base, token: TOKEN, store: memory, fetch: service.fetch }).device.setUp({ models: ['scribe'] });
  const secret = memory.names().find((name) => name.startsWith('secret-'))!;
  assert.ok(!Buffer.from((await memory.get(secret))!).subarray(0, SEALED.length).equals(Buffer.from(SEALED)));
});

test('a store key given is never left unused: a store made from MemoryStore is sealed, and so is a MemoryStore given one', async (t) => {
  const before = process.env.BLINDAPI_STORE_KEY;
  delete process.env.BLINDAPI_STORE_KEY;
  t.after(() => (before === undefined ? delete process.env.BLINDAPI_STORE_KEY : (process.env.BLINDAPI_STORE_KEY = before)));
  // An adapter made from MemoryStore for convenience, keeping its things elsewhere.
  class Recording extends MemoryStore {
    readonly kept = new Kept();
    override get = (name: string) => this.kept.get(name);
    override put = (name: string, value: Uint8Array) => this.kept.put(name, value);
    override remove = (name: string) => this.kept.remove(name);
    override compareAndSet = (name: string, expected: Uint8Array | undefined, value: Uint8Array) => this.kept.compareAndSet(name, expected, value);
  }
  const service = new FakeService(PARAMS, undefined, FORMS);
  const recording = new Recording();
  const client = new BlindAPI({ baseUrl: service.base, token: TOKEN, store: recording, storeKey: KEY, fetch: service.fetch });
  await client.device.setUp({ models: ['scribe'] });
  assert.equal(secrets(recording.kept).length, 1);
  assert.ok(recording.kept.sealed() && recording.kept.swaps > 0, [...recording.kept.things.keys()].join());
  // Without a key it is still a store of the program's own, which needs one.
  assert.throws(() => new BlindAPI({ baseUrl: service.base, token: TOKEN, store: new Recording() }), UnusableError);
  // A MemoryStore with a key: sealed in memory.
  const memory = new MemoryStore();
  await new BlindAPI({ baseUrl: service.base, token: TOKEN, store: memory, storeKey: KEY, fetch: service.fetch }).device.setUp({ models: ['scribe'] });
  for (const name of memory.names()) assert.ok(Buffer.from((await memory.get(name))!.subarray(0, SEALED.length)).toString() === SEALED, name);
  // An empty key, given or in the environment, and a key with no store, are mistakes.
  assert.throws(() => new BlindAPI({ baseUrl: service.base, store: new Kept(), storeKey: '' }), (error: Error) => error instanceof UnusableError && /empty/.test(error.message));
  assert.throws(() => new BlindAPI({ baseUrl: service.base, storeKey: KEY }), UnusableError);
  process.env.BLINDAPI_STORE_KEY = ' ';
  assert.throws(() => new BlindAPI({ baseUrl: service.base, store: new Kept() }), (error: Error) => error instanceof UnusableError && /set but empty/.test(error.message));
});

test('a store may keep the very bytes it is given, and answer late', async () => {
  /** Keeps what it is handed as it is, and settles each call a moment later. */
  class AsGiven extends Kept {
    override async put(name: string, value: Uint8Array): Promise<void> {
      await new Promise((resolve) => setTimeout(resolve, 5));
      this.things.set(name, value);
    }
    override async compareAndSet(name: string, expected: Uint8Array | undefined, value: Uint8Array): Promise<boolean> {
      await new Promise((resolve) => setTimeout(resolve, 5));
      const now = this.things.get(name);
      if (now === undefined ? expected !== undefined : expected === undefined || Buffer.compare(now, expected) !== 0) return false;
      this.things.set(name, value);
      return true;
    }
  }
  const service = new FakeService(PARAMS, undefined, FORMS);
  const store = new AsGiven();
  const client = () => new BlindAPI({ baseUrl: service.base, token: TOKEN, store, storeKey: KEY, fetch: service.fetch });
  await client().device.setUp({ models: ['scribe'] });
  const made = secrets(store);
  // What it kept still opens: the same device, found again.
  await client().device.setUp({ models: ['scribe'] });
  assert.deepEqual(secrets(store), made);
  assert.ok(store.sealed());
});

test("the S3 example writes on a condition or not at all", async () => {
  const { S3Store } = await import('../examples/own-store.ts');
  const objects = new Map<string, { body: Uint8Array; tag?: string }>();
  let tags = 0;
  const s3 = {
    async getObject({ Key }: { Key: string }) {
      const found = objects.get(Key);
      if (!found) throw Object.assign(new Error('missing'), { name: 'NoSuchKey' });
      return { Body: { transformToByteArray: async () => found.body }, ETag: found.tag };
    },
    async putObject({ Key, Body, IfMatch, IfNoneMatch }: { Key: string; Body: Uint8Array; IfMatch?: string; IfNoneMatch?: string }) {
      const now = objects.get(Key);
      if ((IfNoneMatch === '*' && now) || (IfMatch !== undefined && now?.tag !== IfMatch)) throw Object.assign(new Error('precondition'), { name: 'PreconditionFailed' });
      objects.set(Key, { body: Body, tag: `"${++tags}"` });
    },
    async deleteObject({ Key }: { Key: string }) {
      objects.delete(Key);
    },
  };
  const store = new S3Store(s3, 'a-made-up-bucket');
  const [one, two] = [new Uint8Array([1]), new Uint8Array([2])];
  assert.equal(await store.compareAndSet('count', undefined, one), true);
  assert.equal(await store.compareAndSet('count', undefined, two), false);
  // Another program writes between the read and the write: the condition loses.
  const read = s3.getObject.bind(s3);
  s3.getObject = async (given) => {
    const found = await read(given);
    objects.set('blindapi/count', { body: two, tag: `"${++tags}"` });
    return found;
  };
  assert.equal(await store.compareAndSet('count', one, new Uint8Array([3])), false);
  s3.getObject = read;
  // An object with no tag gives nothing to write on: nothing is written.
  objects.set('blindapi/count', { body: one });
  await assert.rejects(store.compareAndSet('count', one, two), /no ETag/);
  assert.deepEqual(objects.get('blindapi/count'), { body: one });
});

test('a package store with a method of its own put in is a store of the program, and nothing of what its getters throw is passed on', async (t) => {
  const before = process.env.BLINDAPI_STORE_KEY;
  process.env.BLINDAPI_STORE_KEY = KEY;
  t.after(() => (before === undefined ? delete process.env.BLINDAPI_STORE_KEY : (process.env.BLINDAPI_STORE_KEY = before)));
  // A MemoryStore made to keep its things elsewhere, its class unchanged: sealed, with the
  // environment's key, and its compareAndSet used.
  const kept = new Kept();
  const decorated = Object.assign(new MemoryStore(), {
    get: kept.get.bind(kept),
    put: kept.put.bind(kept),
    remove: kept.remove.bind(kept),
    compareAndSet: kept.compareAndSet.bind(kept),
  });
  const service = new FakeService(PARAMS, undefined, FORMS);
  await new BlindAPI({ baseUrl: service.base, token: TOKEN, store: decorated, fetch: service.fetch }).device.setUp({ models: ['scribe'] });
  assert.ok(secrets(kept).length === 1 && kept.sealed() && kept.swaps > 0, [...kept.things.keys()].join());
  delete process.env.BLINDAPI_STORE_KEY;
  assert.throws(() => new BlindAPI({ baseUrl: service.base, store: Object.assign(new MemoryStore(), { put: kept.put.bind(kept) }) }), UnusableError);
  // A folder takes no key.
  assert.throws(() => new BlindAPI({ baseUrl: service.base, store: new FolderStore(os.tmpdir()), storeKey: KEY }), (error: Error) => error instanceof UnusableError && /folder/.test(error.message));
  // What a store's getter throws, or a lookup of what it is, stays the store's.
  const secret = 'postgres://someone:a-made-up-password@db.example/blindapi';
  const throwing = {
    get: kept.get.bind(kept),
    get put(): never {
      throw new Error(`could not connect to ${secret}`);
    },
    remove: kept.remove.bind(kept),
    compareAndSet: kept.compareAndSet.bind(kept),
  } as unknown as OwnStore;
  const lying = new Proxy({}, { getPrototypeOf: () => { throw new Error(secret); } }) as unknown as OwnStore;
  for (const store of [throwing, lying]) {
    const refused = (() => {
      try {
        new BlindAPI({ baseUrl: service.base, store, storeKey: KEY });
        return undefined;
      } catch (error) {
        return error as Error;
      }
    })();
    assert.ok(refused instanceof TypeError && !refused.message.includes(secret) && refused.cause === undefined, String(refused));
  }
});

test('a wrapper over a package store is a store of the program, and the package uses its own methods on the stores it made', async (t) => {
  const before = process.env.BLINDAPI_STORE_KEY;
  process.env.BLINDAPI_STORE_KEY = KEY;
  t.after(() => (before === undefined ? delete process.env.BLINDAPI_STORE_KEY : (process.env.BLINDAPI_STORE_KEY = before)));
  const service = new FakeService(PARAMS, undefined, FORMS);
  // A proxy over a MemoryStore that hands its calls to the program's adapter: its prototype is
  // MemoryStore's and it has no methods of its own, and it is sealed all the same.
  const kept = new Kept();
  const forward = (target: object, name: string | symbol) => {
    const value = Reflect.get(name in kept ? kept : target, name) as unknown;
    return typeof value === 'function' ? value.bind(name in kept ? kept : target) : value;
  };
  const wrapped = new Proxy(new MemoryStore(), { get: forward }) as MemoryStore;
  await new BlindAPI({ baseUrl: service.base, token: TOKEN, store: wrapped, fetch: service.fetch }).device.setUp({ models: ['scribe'] });
  assert.ok(secrets(kept).length === 1 && kept.sealed() && kept.swaps > 0, [...kept.things.keys()].join());
  // Its getter throws what the program's driver threw, or its very kind can't be asked: no store,
  // refused at once with the same fixed words, and nothing of what it threw comes out.
  const secret = 'postgres://someone:a-made-up-password@db.example/blindapi';
  const failing = new Proxy(new MemoryStore(), { get: (target, name) => { if (name === 'get') throw new Error(secret); return Reflect.get(target, name); } }) as MemoryStore;
  const unaskable = new Proxy(new Kept(), { getPrototypeOf: () => { throw new Error(secret); } }) as unknown as OwnStore;
  for (const store of [failing, unaskable]) {
    assert.throws(() => new BlindAPI({ baseUrl: service.base, store }), (error: Error) => error instanceof TypeError && !error.message.includes(secret) && error.cause === undefined);
  }
});

test('what a program puts on a package store after making it is never what reads or writes its keys', async () => {
  const service = new FakeService(PARAMS, undefined, FORMS);
  const secret = 'a-made-up-secret-of-the-program';
  for (const [kind, make, kept] of [
    ['MemoryStore', () => new MemoryStore(), (store: MemoryStore | FolderStore) => MemoryStore.prototype.names.call(store as MemoryStore)],
    ['FolderStore', () => new FolderStore(path.join(scratch('own'), 'home')), (store: MemoryStore | FolderStore) => fs.readdirSync((store as FolderStore).path)],
  ] as const) {
    const store = make();
    const client = new BlindAPI({ baseUrl: service.base, token: TOKEN, store, fetch: service.fetch });
    // Afterwards: every method the program could replace, each noting its call and throwing.
    const ran: string[] = [];
    for (const method of ['get', 'put', 'putNew', 'remove', 'update', 'room', 'compareAndSet']) {
      Object.defineProperty(store, method, { value: async () => { ran.push(method); throw new Error(secret); } });
    }
    await client.device.setUp({ models: ['scribe'] });
    assert.deepEqual(ran, [], kind);
    assert.ok(kept(store).some((name) => name.startsWith('secret-')), `${kind}: ${kept(store).join()}`);
  }
});
