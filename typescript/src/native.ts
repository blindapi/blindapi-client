// The Rust library, as this package reaches it: the WebAssembly module, and for each model a
// device of the module's (`wasm/src/device.rs`), which is the library's own calls over two
// things only a page can bring: how a request is sent (`fetch`) and where the device keeps
// its things (a `Store`).
//
// Everything that is computed or decided is the Rust library's: keys, sealing, opening,
// every call to the service and the order they are made in (the first run, the keys in two
// uploads, sessions, a step on a page, a text, a text's label), the counts kept under a key,
// the checks on a release and on every reply. Nothing of that is written here or anywhere in
// this package. This file
// makes the devices, sends what they ask to have sent, and makes their calls one after
// another.
//
// What holds here as everywhere: the secret key and everything decrypted stay inside the
// module and the store, and are in no request, no error text and no log.

import type * as Module from '../wasm/blindapi_wasm.js';
import { fromModule } from './errors.js';
import type { KeyWorkers } from './key-workers.js';
import { Log } from './log.js';
import type { Store } from './store.js';

export type Wasm = typeof Module;

/** What differs between where the client runs: how the WebAssembly module is read. */
export type LoadWasm = () => Promise<Wasm>;

/** And whether there is something beside the client to make a device's keys with. */
export type LendWorkers = () => Promise<KeyWorkers | undefined>;

type Send = (
  method: string,
  url: string,
  headers: [string, string][],
  body: Uint8Array | undefined,
  timeoutSeconds: number,
  again: boolean,
) => Promise<{ status: number; headers: [string, string][]; body: Uint8Array }>;

/** Whether a request failed because the other side had closed the connection, as Node's
 * `fetch` says it. A browser does not say, and sends such a request again by itself. */
function closed(failure: unknown): boolean {
  const code = (failure as { cause?: { code?: unknown } } | undefined)?.cause?.code;
  return code === 'ECONNRESET' || code === 'EPIPE' || code === 'UND_ERR_SOCKET';
}

/** One request, sent exactly as the library made it: no redirect followed, nothing of the
 * page's own added (no cookie, no cache), and the answer handed back whatever its status. A
 * request that gets no answer rejects, and the library names it without its address. One the
 * library says may go `again` is sent once more when its connection turned out to be closed:
 * a server closes a kept-open one when it likes, and a program that was busy has not seen it. */
function sender(fetch: typeof globalThis.fetch, log: Log): Send {
  return async (method, url, headers, body, timeoutSeconds, again) => {
    const once = () =>
      fetch(url, {
        method,
        headers,
        body: body as BodyInit | undefined,
        redirect: 'manual',
        credentials: 'omit',
        cache: 'no-store',
        signal: AbortSignal.timeout(timeoutSeconds * 1000),
      });
    const response = await once().catch(async (failure: unknown) => {
      if (!again || !closed(failure)) throw failure;
      log.say('debug', 'blindapi.http', `${method} request: its connection was closed before an answer, and it is sent once more`);
      // Node hears of every other connection that was closed meanwhile before this one goes.
      await new Promise((resolve) => setTimeout(resolve, 0));
      return once();
    });
    return { status: response.status, headers: [...response.headers], body: new Uint8Array(await response.arrayBuffer()) };
  };
}

/** What a call of the module rejected with, as the client's error of the same kind; what a
 * callback of the caller's threw is the caller's own and is left as it is. */
function raised(thrown: unknown): unknown {
  return typeof (thrown as { kind?: unknown })?.kind === 'string' ? fromModule(thrown) : thrown;
}

/** The name a store keeps a device's sign-in under: the `blindapi` program's own file, so
 * that one folder signs in the program, the Python package and this one. */
const ACCOUNT_FILE = 'account.json';

/** The module's devices, a model each, over one store and one way of sending. */
export class Devices {
  readonly store: Store;
  readonly base: string;
  /** Where the client's lines go (`log.ts`). */
  readonly log: Log;
  #kept?: Promise<void>;
  readonly #load: LoadWasm;
  readonly #send: Send;
  readonly #keysAtOnce: boolean;
  readonly #workers?: LendWorkers;
  #token?: string;
  #wasm?: Promise<Wasm>;
  readonly #devices = new Map<string, Module.Device>();
  readonly #lanes = new Map<string, Promise<unknown>>();

  constructor(
    base: string,
    store: Store,
    load: LoadWasm,
    fetch: typeof globalThis.fetch,
    token: string | undefined,
    keysAtOnce: boolean,
    log = new Log(),
    workers?: LendWorkers,
  ) {
    this.base = base;
    this.store = store;
    this.log = log;
    this.#load = load;
    this.#send = sender(fetch, log);
    this.#token = token;
    this.#keysAtOnce = keysAtOnce;
    // Asked once a key bundle, by the library.
    this.#workers =
      workers &&
      (async () => {
        const lent = await workers();
        if (!lent) this.log.say('info', 'blindapi.setup', "this page can start no web worker for the package, so its keys are made in the page itself, which does not answer meanwhile");
        return lent;
      });
  }

  /** The module, read at the first use; the library's lines go to the client's logger. */
  wasm(): Promise<Wasm> {
    this.#wasm ??= this.#load().then((wasm) => {
      this.log.attach(wasm);
      return wasm;
    });
    return this.#wasm;
  }

  /**
   * The token that signs this device's calls, after a look at what the store keeps: where
   * the client was given none, the sign-in the store keeps (`signIn`, or in a folder the
   * `blindapi` program's or the Python package's) is used, for the service it was made with
   * and no other.
   */
  async account(): Promise<string | undefined> {
    this.#kept ??= (async () => {
      if (this.#token !== undefined) return;
      const kept = await this.store.get(ACCOUNT_FILE);
      if (kept === undefined) return;
      let account: { backend?: unknown; token?: unknown };
      try {
        account = JSON.parse(new TextDecoder().decode(kept)) as { backend?: unknown; token?: unknown };
      } catch {
        return;
      }
      const same = typeof account.backend === 'string' && account.backend.replace(/\/+$/, '') === this.base;
      // Signed in meanwhile (a token given, a sign-in finished): that one stands.
      if (same && typeof account.token === 'string' && account.token && this.#token === undefined) this.sign(account.token);
    })();
    await this.#kept;
    return this.#token;
  }

  /** Keep the sign-in in the store, where the next client of the store finds it. */
  async keepAccount(): Promise<void> {
    if (this.#token === undefined) return;
    await this.store.put(ACCOUNT_FILE, new TextEncoder().encode(JSON.stringify({ backend: this.base, token: this.#token })));
  }

  /** Forget the sign-in the store keeps, and sign every device out. */
  async forgetAccount(): Promise<void> {
    await this.store.remove(ACCOUNT_FILE);
    this.sign(undefined);
  }

  get token(): string | undefined {
    return this.#token;
  }

  /** The token that signs every device's calls from now on; with none, nobody is signed in. */
  sign(token: string | undefined): void {
    this.#token = token;
    if (token === undefined) {
      // A device cannot be un-signed: the next call makes new ones.
      for (const device of this.#devices.values()) device.free();
      this.#devices.clear();
    } else {
      for (const device of this.#devices.values()) device.sign(token);
    }
  }

  /**
   * One call of a model's device, made after the calls asked of it before: a device does
   * one thing at a time. `lane` names a second device for the same model, for what must not
   * wait behind the model's own calls (the rest of the keys on its way, the account's calls).
   */
  run<T>(model: string, work: (device: Module.Device) => Promise<T>, lane = model): Promise<T> {
    const turn = async (): Promise<T> => {
      const wasm = await this.wasm();
      await this.account();
      let device = this.#devices.get(lane);
      if (!device) {
        try {
          device = new wasm.Device(this.base, model, this.#send, this.store, this.#keysAtOnce, this.#workers);
        } catch (thrown) {
          throw raised(thrown);
        }
        if (this.#token !== undefined) device.sign(this.#token);
        this.#devices.set(lane, device);
      }
      try {
        return await work(device);
      } catch (thrown) {
        throw raised(thrown);
      }
    };
    const after = this.#lanes.get(lane) ?? Promise.resolve();
    const done = after.then(turn, turn);
    // The lane goes on whatever this call came to.
    this.#lanes.set(lane, done.catch(() => undefined));
    return done;
  }
}
