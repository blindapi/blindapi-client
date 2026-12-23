// Where a device keeps its things: the secret key, the model's files, and a note of the key
// upload while it is unfinished. What is kept under a name that starts with `secret-` is the
// secret key, and under `upload-root.bin` something as secret: a store keeps them where only
// its owner reads them, never sends them anywhere and never writes them to a log.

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
   * is). A store that several programs or pages may use at once lets nobody else read or
   * write the thing between the two. The library counts what was sent under a key through
   * this, so that two programs under one key each count their own pages; a store without it
   * is a store with one user, and the library then reads and writes.
   */
  update?(name: string, change: (kept: Uint8Array | undefined) => Uint8Array | undefined): Promise<void>;
}

/** A store in memory, for a device that keeps nothing between runs: its keys are made again every time. */
export class MemoryStore implements Store {
  readonly #kept = new Map<string, Uint8Array>();

  async get(name: string): Promise<Uint8Array | undefined> {
    return this.#kept.get(name)?.slice();
  }

  async put(name: string, bytes: Uint8Array): Promise<void> {
    this.#kept.set(name, bytes.slice());
  }

  async putNew(name: string, bytes: Uint8Array): Promise<void> {
    if (this.#kept.has(name)) throw new StoreError(`${name} is already there`);
    await this.put(name, bytes);
  }

  async remove(name: string): Promise<void> {
    this.#kept.delete(name);
  }

  async update(name: string, change: (kept: Uint8Array | undefined) => Uint8Array | undefined): Promise<void> {
    const next = change(this.#kept.get(name)?.slice());
    if (next !== undefined) this.#kept.set(name, next.slice());
  }

  names(): string[] {
    return [...this.#kept.keys()].sort();
  }
}
