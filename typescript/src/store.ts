// Where a device keeps its things: the secret key, the model's files, and a note of the key
// upload while it is unfinished. What is kept under a name that starts with `secret-` is the
// secret key, and `upload-root.bin`, `rest.json` and `rotation.json` (each also with a kind of
// work before its name) are as secret, the last two while keys are on their way; `account.json`
// is the sign-in. Take everything for secret: a store keeps it where only its owner reads it,
// never sends it anywhere and never writes it to a log.

import { StoreError } from './errors.js';

/**
 * A store hands out copies and keeps copies: the library wipes what it was handed by `get`
 * once it has taken it, and what it handed to `put` and `putNew` once they have resolved.
 */
export interface Store {
  /** The whole of a thing, or `undefined` when there is no such thing. */
  get(name: string): Promise<Uint8Array | undefined>;
  /** Keep `bytes` under `name`, in place of what was there. */
  put(name: string, bytes: Uint8Array): Promise<void>;
  /** Keep `bytes` under `name` only if nothing is there yet: a secret key is never written over. */
  putNew(name: string, bytes: Uint8Array): Promise<void>;
  /** Forget a thing; no error if it was not there. */
  remove(name: string): Promise<void>;
  /**
   * Change a thing in one step: `change` is called with what is kept (`undefined` for
   * nothing) and what it returns is kept in its place (`undefined`: the thing is left as it
   * is), and nobody else reads or writes the thing between the two. The library counts what
   * was sent under a key through this, so that two programs or tabs under one key each count
   * their own pages.
   */
  update(name: string, change: (kept: Uint8Array | undefined) => Uint8Array | undefined): Promise<void>;
  /** How much more the store can hold, or `undefined` where it cannot say. The library asks
   * before it downloads a model's files or makes keys, and stops there where there is too
   * little. */
  room?(): Promise<Room | undefined>;
}

/**
 * A store of the program's own, in place of a folder: a database, Redis, a bucket, for a
 * machine whose disk is not kept (a container, a platform that wipes it at every restart).
 * `new BlindAPI({ ..., store })`.
 *
 * Everything the library keeps there is sealed first with the store key (`storeKey`, or
 * `$BLINDAPI_STORE_KEY`: 32 random bytes, in hexadecimal or base64), each thing bound to its
 * name: whoever runs the store can't read it, the secret key included, and can't move a thing
 * under another name. Whoever has both the store's contents and the store key can read all of
 * it. What the store's operator can still do is give back an older value it once held, and so
 * set back a key's count: use a store you trust not to be rolled back, though not to be read.
 * Each method is one call to the storage. Two promises the library can't check, and depends on:
 * `get` sees every write that has completed, from any program (never a replica or a cache that
 * lags behind), and `compareAndSet` is one step for each name.
 */
export interface OwnStore {
  /** The whole of a thing, or `undefined` where there is none. */
  get(name: string): Promise<Uint8Array | undefined>;
  /** Keep `value` under `name`, in place of what was there. `value` is the store's to keep as
   * it is: the library hands over a copy of its own, sealed already. */
  put(name: string, value: Uint8Array): Promise<void>;
  /** Forget a thing; nothing happens where there was none. */
  remove(name: string): Promise<void>;
  /** Keep `value` under `name` only if what is there is `expected` byte for byte
   * (`undefined`: nothing is there), in one step that no other write comes between, and say
   * whether it was kept. A key's count depends on this: a store without it is refused. */
  compareAndSet(name: string, expected: Uint8Array | undefined, value: Uint8Array): Promise<boolean>;
}

/** What a store can still hold. */
export interface Room {
  /** Bytes that can still be written there. */
  free: number;
  /** Where that is, for a person: a folder, or the browser's storage. */
  place: string;
  /** How a person has things kept elsewhere, in a sentence, if there is a setting for it. */
  setting?: string;
}

/** What went wrong while something was being kept in `place`: a full disk in words of its own.
 * Nothing half written is left behind. */
export function notKept(failure: unknown, place: string): unknown {
  const { code, name } = (failure ?? {}) as { code?: unknown; name?: unknown };
  if (!['ENOSPC', 'EDQUOT', 'EFBIG'].includes(String(code)) && name !== 'QuotaExceededError') return failure;
  return new StoreError(`there is no space left for ${place}. What was half written is gone; make some space, and try again`, { cause: failure });
}

/** @internal The package's own stores, each as the package made it: only these keep things
 * unsealed, through the package's own methods (a wrapper or a class made from one is not here
 * as it is, and asking a WeakSet runs nothing of the program's). */
export const madeHere = new WeakSet<object>();

/** A store in memory, for a device that keeps nothing between runs: its keys are made again every time. */
export class MemoryStore implements Store {
  readonly #kept = new Map<string, Uint8Array>();

  constructor() {
    if (new.target === MemoryStore) madeHere.add(this);
  }

  async get(name: string): Promise<Uint8Array | undefined> {
    return this.#kept.get(name)?.slice();
  }

  async put(name: string, bytes: Uint8Array): Promise<void> {
    this.#kept.set(name, bytes.slice());
  }

  async putNew(name: string, bytes: Uint8Array): Promise<void> {
    if (this.#kept.has(name)) throw new StoreError(`${name} is already there`);
    // (Its own map, never what is on the object: what a program puts there is not what keeps keys.)
    this.#kept.set(name, bytes.slice());
  }

  async remove(name: string): Promise<void> {
    this.#kept.delete(name);
  }

  async update(name: string, change: (kept: Uint8Array | undefined) => Uint8Array | undefined): Promise<void> {
    const next = change(this.#kept.get(name)?.slice());
    if (next !== undefined) this.#kept.set(name, next.slice());
  }

  /** As a store of the program's own does it (`OwnStore`), for a client given a store key. */
  async compareAndSet(name: string, expected: Uint8Array | undefined, value: Uint8Array): Promise<boolean> {
    const now = this.#kept.get(name);
    const same = now === undefined ? expected === undefined : expected !== undefined && now.length === expected.length && now.every((byte, at) => byte === expected[at]);
    if (same) this.#kept.set(name, value.slice());
    return same;
  }

  names(): string[] {
    return [...this.#kept.keys()].sort();
  }
}
