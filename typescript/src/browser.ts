// The package for a browser: the client with the site's own storage (IndexedDB) for its
// store and the WebAssembly module fetched from beside the package's files.

import init, * as wasm from '../wasm/blindapi_wasm.js';
import { Client } from './client.js';
import type { ClientOptions } from './client.js';
import { StoreError, UnusableError } from './errors.js';
import { keyWorkers } from './key-workers.js';
import { notKept } from './store.js';
import type { Room, Store } from './store.js';
import type { Wasm } from './native.js';

export * from './index.js';

let compiling: Promise<WebAssembly.Module> | undefined;
let loaded: Promise<Wasm> | undefined;

/** The module, fetched and compiled once: the page and its workers run the same one. */
function compiled(): Promise<WebAssembly.Module> {
  compiling ??= (async () => {
    const answer = await fetch(new URL('../wasm/blindapi_wasm_bg.wasm', import.meta.url));
    if (!answer.ok) throw new Error(`the package's WebAssembly file was not served (status ${answer.status})`);
    // Compiled while it arrives, where the server says what the file is.
    const named = answer.headers.get('Content-Type')?.startsWith('application/wasm');
    return named ? WebAssembly.compileStreaming(answer) : WebAssembly.compile(await answer.arrayBuffer());
  })();
  compiling.catch(() => (compiling = undefined));
  return compiling;
}

function load(): Promise<Wasm> {
  loaded ??= compiled().then(async (module) => {
    await init({ module_or_path: module });
    return wasm;
  });
  loaded.catch(() => (loaded = undefined));
  return loaded;
}

/**
 * What the store keeps as it is, by the names the library keeps things under: a model's
 * files, which the service hands to anybody (`params.txt`, `first-params.txt`,
 * `client-model.bin`), the notes of a release and of a key upload (`release.json`,
 * `upload.json`; not `rest.json`, which holds a root while the rest is on its way), each under a model's or a kind of work's name too, and the
 * count of what was sent under a key (`count-...json`).
 *
 * Everything else is sealed. The rule is that way round on purpose: the secret key, the
 * root a bundle in the making grows from, a set of labels a device was taught, and
 * whatever the library keeps next that is as secret, are sealed without anybody having to
 * remember to add a name here. A new thing that is public and large is added to this list.
 */
const open = (name: string) =>
  /(^|-)(params\.txt|first-params\.txt|client-model\.bin|release\.json|upload\.json)$/.test(name) || /^count-[a-z0-9-]+\.json$/.test(name);
const secret = (name: string) => !open(name);

/** What the browser's storage is called to a person. */
const PLACE = "this browser's storage for this site";

/** Why a transaction of the database did not go through. */
function undone(transaction: IDBTransaction): unknown {
  const kept = notKept(transaction.error, PLACE);
  return kept instanceof StoreError ? kept : new StoreError(`the browser's storage: ${transaction.error?.name ?? 'failed'}`);
}

/** A secret as the database holds it: sealed under the database's own key. */
interface Wrapped {
  wrapped: ArrayBuffer;
  iv: Uint8Array;
}

/**
 * The site's own storage as a device's store: one IndexedDB database, which the browser
 * keeps for this origin alone.
 *
 * The secret key is not kept there as it is. It is sealed (AES-GCM) under a key the browser
 * makes for this database and marks as one that cannot be exported, and only the sealed
 * form is stored; the bytes exist in the page for as long as the library is using them. So
 * the database's contents, read or copied as data, do not hold the key.
 *
 * What that does not do: a script that runs in this origin can ask the browser to open the
 * sealed key exactly as the library does. Storage is shared by everything of an origin, and
 * no store can change that. The page that holds a secret key therefore runs no script it
 * does not trust, and is best served from an origin of its own (see the README).
 */
export class IndexedDBStore implements Store {
  readonly #name: string;
  #database?: Promise<IDBDatabase>;
  #key?: Promise<CryptoKey>;

  constructor(name = 'blindapi') {
    this.#name = name;
  }

  #open(): Promise<IDBDatabase> {
    this.#database ??= new Promise((resolve, reject) => {
      // Version 2 added the place for the key that seals the secret.
      const opening = indexedDB.open(this.#name, 2);
      opening.onupgradeneeded = () => {
        const names = opening.result.objectStoreNames;
        if (!names.contains('kept')) opening.result.createObjectStore('kept');
        if (!names.contains('keys')) opening.result.createObjectStore('keys');
      };
      opening.onsuccess = () => resolve(opening.result);
      opening.onerror = () => reject(new StoreError(`the browser's storage could not be opened`));
    });
    return this.#database;
  }

  async #run<T>(mode: IDBTransactionMode, work: (kept: IDBObjectStore) => IDBRequest<T>, among = 'kept'): Promise<T> {
    const database = await this.#open();
    return new Promise((resolve, reject) => {
      const transaction = database.transaction(among, mode);
      const request = work(transaction.objectStore(among));
      transaction.oncomplete = () => resolve(request.result);
      const failed = () => reject(undone(transaction));
      transaction.onerror = failed;
      transaction.onabort = failed;
    });
  }

  /** The key secrets are sealed under: made once for this database, by the browser, as a
   * key that cannot be exported, and kept as the browser keeps such keys. */
  #sealing(): Promise<CryptoKey> {
    this.#key ??= (async () => {
      if (!globalThis.crypto?.subtle) {
        throw new StoreError('a secret key is kept only where the browser can seal it: a page served over https, or from this machine');
      }
      const read = () => this.#run<CryptoKey | undefined>('readonly', (keys) => keys.get('sealing'), 'keys');
      const have = await read();
      if (have) return have;
      const made = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
      try {
        await this.#run('readwrite', (keys) => keys.add(made, 'sealing'), 'keys');
        return made;
      } catch {
        // Another tab of this origin made one at the same moment: that one is the key.
        const theirs = await read();
        if (!theirs) throw new StoreError("the browser's storage kept no key to seal the secret under");
        return theirs;
      }
    })();
    return this.#key;
  }

  async #sealed(name: string, bytes: Uint8Array): Promise<Wrapped> {
    const iv = crypto.getRandomValues(new Uint8Array(12));
    // Sealed for this name: a sealed value put under another name does not open.
    const additionalData = new TextEncoder().encode(name);
    const wrapped = await crypto.subtle.encrypt({ name: 'AES-GCM', iv, additionalData }, await this.#sealing(), bytes as BufferSource);
    return { wrapped, iv };
  }

  async get(name: string): Promise<Uint8Array | undefined> {
    const found = await this.#run<Uint8Array | Wrapped | undefined>('readonly', (kept) => kept.get(name));
    if (found === undefined || !secret(name)) return found as Uint8Array | undefined;
    if (found instanceof Uint8Array) {
      // Left as it was by a version of this library from before secrets were sealed: sealed
      // now, and only in its own place. Another tab may have put a new key there while this
      // one was being sealed; then that one is what is kept, and what is read.
      const sealed = await this.#sealed(name, found);
      const written = await this.#step(name, (now) => (same(now, found) ? sealed : undefined));
      return written ? found : this.get(name);
    }
    return this.#opened(name, found);
  }

  /** What a sealed thing holds; one left as it was by an earlier version is what it is. */
  async #opened(name: string, found: Uint8Array | Wrapped): Promise<Uint8Array> {
    if (found instanceof Uint8Array) return found;
    const additionalData = new TextEncoder().encode(name);
    try {
      const opened = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: found.iv as BufferSource, additionalData }, await this.#sealing(), found.wrapped);
      return new Uint8Array(opened);
    } catch (failure) {
      if (failure instanceof StoreError) throw failure;
      throw new StoreError(`the browser's storage: what is kept as ${name} does not open under this database's key`);
    }
  }

  async put(name: string, bytes: Uint8Array): Promise<void> {
    const value = secret(name) ? await this.#sealed(name, bytes) : bytes;
    await this.#run('readwrite', (kept) => kept.put(value, name));
  }

  async putNew(name: string, bytes: Uint8Array): Promise<void> {
    const value = secret(name) ? await this.#sealed(name, bytes) : bytes;
    await this.#run('readwrite', (kept) => kept.add(value, name));
  }

  async remove(name: string): Promise<void> {
    await this.#run('readwrite', (kept) => kept.delete(name));
  }

  /** What the browser itself estimates that this site can still keep. */
  async room(): Promise<Room | undefined> {
    const said = await globalThis.navigator?.storage?.estimate?.().catch(() => undefined);
    if (said?.quota === undefined || said.usage === undefined) return undefined;
    return { free: Math.max(0, said.quota - said.usage), place: PLACE };
  }

  /**
   * A thing changed in one step: one transaction of the database, during which the browser
   * lets no other tab or worker of this origin read or write the thing.
   *
   * A sealed thing cannot be opened or sealed inside a transaction (the browser's sealing is
   * asynchronous and a transaction does not wait for it). For one, what is to be kept is
   * worked out beside the transaction, and the transaction then keeps it only if what is
   * there is still the very seal that was read (each has an `iv` of its own); if another
   * tab changed it meanwhile, all of it is done again from what is there now. So `change`
   * may be called more than once, and what it answered last is what was kept.
   */
  async update(name: string, change: (kept: Uint8Array | undefined) => Uint8Array | undefined): Promise<void> {
    if (!secret(name)) {
      await this.#step(name, (found) => change(found as Uint8Array | undefined));
      return;
    }
    for (;;) {
      const before = await this.#run<Uint8Array | Wrapped | undefined>('readonly', (kept) => kept.get(name));
      const next = change(before === undefined ? undefined : await this.#opened(name, before));
      if (next === undefined) return;
      const sealed = await this.#sealed(name, next);
      if (await this.#step(name, (found) => (same(found, before) ? sealed : undefined))) return;
    }
  }

  /** One transaction: what is there is read, and what `next` answers for it (if anything)
   * is written in its place. Whether anything was written. */
  async #step(name: string, next: (found: Uint8Array | Wrapped | undefined) => Uint8Array | Wrapped | undefined): Promise<boolean> {
    const database = await this.#open();
    return new Promise((resolve, reject) => {
      const transaction = database.transaction('kept', 'readwrite');
      const kept = transaction.objectStore('kept');
      const read = kept.get(name) as IDBRequest<Uint8Array | Wrapped | undefined>;
      let written = false;
      read.onsuccess = () => {
        try {
          const value = next(read.result);
          if (value === undefined) return;
          kept.put(value, name);
          written = true;
        } catch (failure) {
          reject(failure);
          transaction.abort();
        }
      };
      transaction.oncomplete = () => resolve(written);
      const failed = () => reject(undone(transaction));
      transaction.onerror = failed;
      transaction.onabort = failed;
    });
  }
}

/** Whether two things the database held are the same one: the same seal, by its `iv`, or
 * the same bytes. */
function same(one: Uint8Array | Wrapped | undefined, other: Uint8Array | Wrapped | undefined): boolean {
  if (one === undefined || other === undefined) return one === other;
  if (one instanceof Uint8Array !== other instanceof Uint8Array) return false;
  const [a, b] = [one, other].map((kept) => (kept instanceof Uint8Array ? kept : kept.iv)) as [Uint8Array, Uint8Array];
  return a.length === b.length && a.every((byte, at) => byte === b[at]);
}

/** An API key in a page is one that anybody who opens the page can read. */
const KEY_REFUSED = 'an API key is for a program that runs by itself, not for a page: anybody who opens the page can read it. A page signs in (signIn)';

export interface BlindAPIOptions extends Omit<ClientOptions, 'store'> {
  /** Where the device keeps its things, instead of this origin's IndexedDB. */
  store?: Store;
}

/**
 * A BlindAPI account, on this device.
 *
 * Then a namespace a model, such as `client.tacet`: its first request sets this device up for it.
 */
export class BlindAPI extends Client {
  constructor(options: BlindAPIOptions) {
    if ((options as { apiKey?: unknown }).apiKey !== undefined) throw new UnusableError(KEY_REFUSED);
    // A page shows a sign-in's address and code itself (`onOffer`): nobody reads its console.
    super({ ...options, store: options.store ?? new IndexedDBStore() }, load, {
      deviceName: 'a browser',
      workers: async () => keyWorkers(await compiled()),
      keyRefused: KEY_REFUSED,
    });
  }
}
