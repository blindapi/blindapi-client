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
import { UnusableError, fromModule } from './errors.js';
import type { KeyWorkers } from './key-workers.js';
import type { Live } from './live.js';
import { Log } from './log.js';
import type { OwnStore, Store } from './store.js';

export type Wasm = typeof Module;

/** What differs between where the client runs: how the WebAssembly module is read. */
export type LoadWasm = () => Promise<Wasm>;

/** And whether there is something beside the client to make a device's keys with. */
export type LendWorkers = () => Promise<KeyWorkers | undefined>;

/** The display of the program's work, where one is to be drawn. */
export type Shows = (wasm: Wasm) => Live | undefined;

/** Where a device's work is shown: as the step that is running, for one a caller waits for; as
 * a line under it, for one that works beside the caller's calls; or nowhere. */
export type Shown = 'running' | 'beside' | 'nowhere';

type Send = (
  method: string,
  url: string,
  headers: [string, string][],
  body: Uint8Array | undefined,
  timeoutSeconds: number,
  again: boolean,
  mostBytes: number,
) => Promise<{ status: number; headers: [string, string][]; body: Uint8Array }>;

/** Whether a request failed because the other side had closed the connection, as Node's
 * `fetch` says it. A browser does not say, and sends such a request again by itself. */
function closed(failure: unknown): boolean {
  const code = (failure as { cause?: { code?: unknown } } | undefined)?.cause?.code;
  return code === 'ECONNRESET' || code === 'EPIPE' || code === 'UND_ERR_SOCKET';
}

/** An answer that goes on past what the library takes. */
class AnswerTooLargeError extends Error {
  override name = 'AnswerTooLargeError';
}

/** What an answer holds, counted as it arrives: past `most` bytes nothing more is read. */
async function read(response: Response, most: number): Promise<Uint8Array> {
  const pieces: Uint8Array[] = [];
  let size = 0;
  const arriving = response.body?.getReader();
  while (arriving) {
    const { done, value } = await arriving.read();
    if (done) break;
    size += value.byteLength;
    if (size > most) {
      await arriving.cancel().catch(() => undefined);
      throw new AnswerTooLargeError();
    }
    pieces.push(value);
  }
  if (pieces.length === 1) return pieces[0]!;
  const whole = new Uint8Array(size);
  let at = 0;
  for (const piece of pieces) {
    whole.set(piece, at);
    at += piece.byteLength;
  }
  return whole;
}

/** One request, sent exactly as the library made it: no redirect followed, nothing of the
 * page's own added (no cookie, no cache), and the answer handed back whatever its status. A
 * request that gets no answer rejects, and the library names it without its address. One the
 * library says may go `again` is sent once more when its connection turned out to be closed:
 * a server closes a kept-open one when it likes, and a program that was busy has not seen it. */
function sender(fetch: typeof globalThis.fetch, log: Log): Send {
  return async (method, url, headers, body, timeoutSeconds, again, mostBytes) => {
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
    return { status: response.status, headers: [...response.headers], body: await read(response, mostBytes) };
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

/** A store of the program's own and the key everything in it is sealed with. The sealing, and
 * every change made in one step on it, are the library's (`blindapi::own`). */
export interface Sealing {
  own: OwnStore;
  key: string;
}

/** The module's devices, a model each, over one store and one way of sending. */
export class Devices {
  readonly #store: Store | Sealing;
  /** The program's store as the library seals it, once the module is read. */
  #sealed?: Module.OwnStore;
  readonly base: string;
  /** Where the client's lines go (`log.ts`). */
  readonly log: Log;
  #kept?: Promise<void>;
  readonly #load: LoadWasm;
  readonly #send: Send;
  readonly #keysAtOnce: boolean;
  readonly #workers?: LendWorkers;
  readonly #shows?: Shows;
  readonly #keyRefused?: string;
  /** The API key the client was given as one, which then has to be one. */
  readonly #key?: string;
  /** A token the client was given that is checked before it is installed (`account`): every
   * one in a page, and an API key. */
  #given?: string;
  #live?: Live;
  #token?: string;
  #wasm?: Promise<Wasm>;
  #loaded?: Wasm;
  readonly #devices = new Map<string, Module.Device>();
  readonly #lanes = new Map<string, Promise<unknown>>();
  /** The lanes with a call under way. */
  readonly #running = new Set<string>();

  constructor(
    base: string,
    store: Store | Sealing,
    load: LoadWasm,
    fetch: typeof globalThis.fetch,
    token: string | undefined,
    keysAtOnce: boolean,
    log = new Log(),
    workers?: LendWorkers,
    shows?: Shows,
    keyRefused?: string,
    asKey = false,
  ) {
    this.base = base;
    this.#store = store;
    this.log = log;
    this.#load = load;
    this.#send = sender(fetch, log);
    this.#keysAtOnce = keysAtOnce;
    this.#shows = shows;
    this.#keyRefused = keyRefused;
    if (asKey) this.#key = token;
    if (asKey || keyRefused !== undefined) this.#given = token;
    else this.#token = token;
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
      // (A store key that is no key is an error of every call.)
      try {
        if ('own' in this.#store) this.#sealed = new wasm.OwnStore(this.#store.own, this.#store.key);
      } catch (thrown) {
        throw raised(thrown);
      }
      this.#loaded = wasm;
      this.log.attach(wasm);
      this.#live = this.#shows?.(wasm);
      return wasm;
    });
    return this.#wasm;
  }

  /** The display of this client's work, if one is drawn. Whether it is, is the library's to
   * say. */
  async live(): Promise<Live | undefined> {
    if (this.#shows) await this.wasm();
    return this.#live;
  }

  /** The program is ending now, and keys were still on their way: said where the client shows
   * or logs what it does, and nowhere else. (There is no waiting for anything any more.) */
  cutShort(): void {
    const line = this.#loaded?.cutShort();
    if (line === undefined) return;
    this.log.say('info', 'blindapi.setup', line);
    this.#live?.say(line);
  }

  /** A call of the caller's from its start to its end: what it does is shown meanwhile. */
  async during<T>(work: () => Promise<T>): Promise<T> {
    const live = await this.live();
    return live ? live.during(work) : work();
  }

  /** A callback of the caller's, before which the display is taken off the screen: it may
   * write something. */
  settled<Given extends unknown[]>(callback: (...given: Given) => void): (...given: Given) => void {
    return (...given) => {
      this.#live?.settle();
      callback(...given);
    };
  }

  /**
   * The token that signs this device's calls, after a look at what the store keeps: where
   * the client was given none, the sign-in the store keeps (`signIn`, or in a folder the
   * `blindapi` program's or the Python package's) is used, for the service it was made with
   * and no other.
   */
  async account(): Promise<string | undefined> {
    this.#kept ??= (async () => {
      const given = this.#given;
      if (given !== undefined) {
        this.#given = undefined;
        // (One that can't be used here is an error of every call, and never installed.)
        const refused = await this.refused(given);
        if (refused) throw new UnusableError(refused);
        if (this.#token === undefined) this.sign(given);
        return;
      }
      // (A store of the program's own keeps no sign-in: such a client is given a key or a token.)
      if (this.#token !== undefined || !this.#plain) return;
      const kept = await this.#plain.get(ACCOUNT_FILE);
      if (kept === undefined) return;
      let account: { backend?: unknown; token?: unknown };
      try {
        account = JSON.parse(new TextDecoder().decode(kept)) as { backend?: unknown; token?: unknown };
      } catch {
        return;
      }
      const same = typeof account.backend === 'string' && account.backend.replace(/\/+$/, '') === this.base;
      // (An API key where none is taken, a page's, is not taken from the store either.)
      if (!same || typeof account.token !== 'string' || !account.token || (await this.refused(account.token))) return;
      // Signed in meanwhile (a token given, a sign-in finished): that one stands.
      if (this.#token === undefined) this.sign(account.token);
    })();
    await this.#kept;
    return this.#token;
  }

  /** Keep the sign-in in the store, where the next client of the store finds it (not in a
   * store of the program's own). The library does it, and ends the one that was there before:
   * a device's keys go with its one sign-in. What is left to do where it could not. */
  async keepAccount(): Promise<string | undefined> {
    if (this.#token === undefined || !this.#plain) return undefined;
    return (await this.run('scribe', (device) => device.keepSignIn(), 'sign-in')) as string | undefined;
  }

  /** Forget the sign-in the store keeps, and sign every device out. */
  async forgetAccount(): Promise<void> {
    // (Signed out here whatever the removal comes to.)
    try {
      await this.#plain?.remove(ACCOUNT_FILE);
    } finally {
      this.sign(undefined);
    }
  }

  /** The store, where it is one of the package's (a sign-in is kept there). */
  get #plain(): Store | undefined {
    return 'own' in this.#store ? undefined : this.#store;
  }

  get token(): string | undefined {
    return this.#token;
  }

  /** Why `token` is not taken here, if it is not: spaces around it, an API key that is not
   * whole, an API key where none is (a page), or the key the client was given as one that is
   * none. The library tells a key from a device's sign-in, and a whole key from a part. */
  async refused(token: string): Promise<string | undefined> {
    const wasm = await this.wasm();
    if (!token.trim()) return 'the API key or token is empty';
    if (token !== token.trim()) return 'the API key or token has spaces around it: check how it was copied';
    const key = wasm.isApiKey(token);
    if (key && !wasm.isWholeApiKey(token)) return 'the API key is not whole: check that it was copied whole, or make a new one in the app';
    if (key && this.#keyRefused !== undefined) return this.#keyRefused;
    if (!key && token === this.#key) return 'the API key is not one made in the app: check that it was copied whole';
    return undefined;
  }

  /** Whether the calls are signed with an API key, which the library tells from a device's
   * sign-in. */
  async signedWithKey(): Promise<boolean> {
    const token = await this.account();
    return token !== undefined && (await this.wasm()).isApiKey(token);
  }

  /** Stop what the devices of the lanes named so (`rest:`) are doing now, at their next
   * request. A device with nothing under way is left alone. */
  stop(lanes: string): void {
    for (const lane of this.#running) if (lane.startsWith(lanes)) this.#devices.get(lane)?.stop();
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
   * `shown` is where this call's work is shown.
   */
  run<T>(model: string, work: (device: Module.Device) => Promise<T>, lane = model, shown: Shown = 'running'): Promise<T> {
    const turn = async (): Promise<T> => {
      const wasm = await this.wasm();
      await this.account();
      const refused = this.#token !== undefined && (await this.refused(this.#token));
      if (refused) throw new UnusableError(refused);
      let device = this.#devices.get(lane);
      if (!device) {
        try {
          device = this.#sealed
            ? wasm.Device.onOwn(this.base, model, this.#send, this.#sealed, this.#keysAtOnce, this.#workers)
            : new wasm.Device(this.base, model, this.#send, this.#store as Store, this.#keysAtOnce, this.#workers);
        } catch (thrown) {
          throw raised(thrown);
        }
        if (this.#token !== undefined) device.sign(this.#token);
        this.#devices.set(lane, device);
      }
      if (this.#live) {
        if (shown === 'nowhere') device.showNowhere();
        else device.showOn(this.#live.shown, shown === 'beside');
      }
      this.#running.add(lane);
      try {
        return await work(device);
      } catch (thrown) {
        throw raised(thrown);
      } finally {
        this.#running.delete(lane);
      }
    };
    const after = this.#lanes.get(lane) ?? Promise.resolve();
    const done = after.then(turn, turn);
    // The lane goes on whatever this call came to.
    this.#lanes.set(lane, done.catch(() => undefined));
    return done;
  }
}
