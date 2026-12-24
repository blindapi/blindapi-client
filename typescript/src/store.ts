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
  /** How much more the store can hold, or `undefined` where it cannot say. The library asks
   * before it downloads a model's files or makes keys, and stops there where there is too
   * little. */
  room?(): Promise<Room | undefined>;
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
