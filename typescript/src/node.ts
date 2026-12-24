// The package for Node (and for Deno and Bun, which read files the same way): the client
// with a folder for its store and the WebAssembly module read from the package's own files.

import { randomBytes } from 'node:crypto';
import { constants } from 'node:fs';
import { chmod, link, mkdir, open, readFile, rename, rm, stat, statfs } from 'node:fs/promises';
import { Socket } from 'node:net';
import { homedir, hostname } from 'node:os';
import path from 'node:path';

import { Client, describeOffer } from './client.js';
import type { Beside, ClientOptions } from './client.js';
import { StoreError, UnusableError } from './errors.js';
import { Live } from './live.js';
import type { Session, Sessions } from './sessions.js';
import { MemoryStore, madeHere, notKept } from './store.js';
import type { OwnStore, Room, Store } from './store.js';
import type { Sealing, Wasm } from './native.js';
import { load } from './read-module.js';

export * from './index.js';

/**
 * A folder as a device's store. The folder is its owner's alone (mode 0700) and so is every
 * file in it (0600); the secret key is written once and never written over. It is the
 * folder the Python library and the `blindapi` program keep: one serves all three.
 */
export class FolderStore implements Store {
  // Everything it does inside goes through its own private parts, never through what is on
  // the object: what a program puts there afterwards is never what reads or writes its keys.
  readonly #path: string;
  #made = false;

  /** `folder` is `$BLINDAPI_HOME`, or `~/.blindapi`, unless given. */
  constructor(folder?: string) {
    this.#path = path.resolve(folder ?? process.env.BLINDAPI_HOME ?? path.join(homedir(), '.blindapi'));
    if (new.target === FolderStore) madeHere.add(this);
  }

  /** The folder. */
  get path(): string {
    return this.#path;
  }

  async #file(name: string): Promise<string> {
    if (!/^[A-Za-z0-9_-][A-Za-z0-9._-]*$/.test(name)) {
      throw new StoreError(`${JSON.stringify(name)} is not a name this folder keeps things under`);
    }
    await this.#folder();
    return path.join(this.#path, name);
  }

  async #folder(): Promise<void> {
    if (this.#made) return;
    await mkdir(this.#path, { recursive: true, mode: 0o700 });
    await chmod(this.#path, 0o700);
    this.#made = true;
  }

  async #write(file: string, bytes: Uint8Array, flags: number): Promise<void> {
    const handle = await open(file, flags, 0o600);
    try {
      await handle.writeFile(bytes);
      await handle.sync();
    } catch (failure) {
      // (Only what this call opened: a file that was there already is not opened by `putNew`.)
      await rm(file, { force: true });
      throw notKept(failure, file);
    } finally {
      await handle.close();
    }
  }

  async get(name: string): Promise<Uint8Array | undefined> {
    return this.#get(name);
  }

  async #get(name: string): Promise<Uint8Array | undefined> {
    try {
      return new Uint8Array(await readFile(await this.#file(name)));
    } catch (failure) {
      if ((failure as NodeJS.ErrnoException).code === 'ENOENT') return undefined;
      throw failure;
    }
  }

  async put(name: string, bytes: Uint8Array): Promise<void> {
    return this.#put(name, bytes);
  }

  async #put(name: string, bytes: Uint8Array): Promise<void> {
    const file = await this.#file(name);
    // Whole or not at all: written beside it, then moved into its place.
    const beside = path.join(this.#path, `.${name}.new`);
    await this.#write(beside, bytes, constants.O_WRONLY | constants.O_CREAT | constants.O_TRUNC);
    await rename(beside, file).catch(async (failure: unknown) => {
      await rm(beside, { force: true });
      throw notKept(failure, file);
    });
  }

  async putNew(name: string, bytes: Uint8Array): Promise<void> {
    await this.#write(await this.#file(name), bytes, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL);
  }

  async remove(name: string): Promise<void> {
    await rm(await this.#file(name), { force: true });
  }

  /** What this user can still write there, as the system says it. */
  async room(): Promise<Room | undefined> {
    await this.#folder();
    const setting = 'Or set $BLINDAPI_HOME (or `home` in the client\'s options) to a folder on a disk with more room.';
    return statfs(this.#path).then(
      ({ bavail, bsize }) => ({ free: bavail * bsize, place: this.#path, setting }),
      () => undefined,
    );
  }

  /**
   * A thing changed in one step, under a lock file beside it (`.NAME.node-lock`): other
   * programs on this folder, and other clients in this one, wait their turn. The Rust
   * library (the `blindapi` program, the Python package) takes the same file under the same
   * rule, so all of them may use one folder at once. The lock is for programs on one
   * computer, unless the folder's storage is known to keep such files the same for all.
   *
   * `change` may be called more than once: where this program held the lock for so long that
   * another took it for dead (a computer that slept in the middle of it), what was read may
   * be old by now, so it is read again.
   */
  async update(name: string, change: (kept: Uint8Array | undefined) => Uint8Array | undefined): Promise<void> {
    await this.#file(name);
    for (;;) {
      const lock = await this.#lock(name);
      try {
        const next = change(await this.#get(name));
        if (next === undefined) return;
        if (!(await lock.isHeld())) continue;
        await this.#put(name, next);
        return;
      } finally {
        await lock.letGo();
      }
    }
  }

  /** Take the lock of `name`, waiting for whoever holds it. */
  async #lock(name: string): Promise<{ isHeld(): Promise<boolean>; letGo(): Promise<void> }> {
    const lock = path.join(this.#path, `.${name}.node-lock`);
    const mine = `${process.pid} ${randomBytes(8).toString('hex')}`;
    const waitedSince = Date.now();
    for (;;) {
      try {
        await this.#write(lock, new TextEncoder().encode(mine), constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL);
        const isHeld = async () => (await holder(lock)) === mine;
        // Only what is still this holder's is let go: a lock that was taken for dead is
        // another's.
        return { isHeld, letGo: async () => void ((await isHeld()) && (await rm(lock, { force: true }))) };
      } catch (failure) {
        if ((failure as NodeJS.ErrnoException).code !== 'EEXIST') throw failure;
      }
      const held = await holder(lock);
      if (held !== undefined && (await dead(lock, held))) {
        // Moved aside under a name of its own, which one program alone can do, and looked
        // at again there: if it is not the dead holder's after all, it goes back.
        const aside = `${lock}.${randomBytes(8).toString('hex')}`;
        const moved = await rename(lock, aside).then(() => true, () => false);
        if (moved && (await holder(aside)) !== held) await link(aside, lock).catch(() => undefined);
        if (moved) await rm(aside, { force: true });
        continue;
      }
      if (Date.now() - waitedSince > 60_000) throw new StoreError(`${name} stayed locked by another program for a minute`);
      await new Promise((resolve) => setTimeout(resolve, 2 + Math.random() * 10));
    }
  }
}

/** What a lock file says of its holder (`PID TOKEN`); `undefined` when there is no lock. */
async function holder(lock: string): Promise<string | undefined> {
  try {
    return await readFile(lock, 'utf8');
  } catch (failure) {
    if ((failure as NodeJS.ErrnoException).code === 'ENOENT') return undefined;
    throw failure;
  }
}

/**
 * Whether a lock was left behind by a program that was killed: its file is older than two
 * seconds and no process of its number runs, or, whoever made it, it is older than half a
 * minute; the step itself takes milliseconds. (That no such process runs is not enough by
 * itself: a holder in another container on the same folder has a number that means nothing
 * here.) The Rust library goes by the same rule.
 */
async function dead(lock: string, held: string): Promise<boolean> {
  const age = await stat(lock).then((made) => Date.now() - made.mtimeMs, () => 0);
  if (age > 30_000) return true;
  const pid = Number(held.split(' ')[0]);
  if (age <= 2_000 || !Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return false;
  } catch (failure) {
    return (failure as NodeJS.ErrnoException).code === 'ESRCH';
  }
}

export interface BlindAPIOptions extends Omit<ClientOptions, 'store'> {
  /** An API key made in the app, which signs the calls of a program that runs by itself (a
   * server, a job, CI) in place of a sign-in. Without it or a `token`, `$BLINDAPI_API_KEY` is
   * used, then `$BLINDAPI_TOKEN`, then the sign-in the folder keeps. Give a key or a token, not
   * both, and keep either as you would a password. */
  apiKey?: string;
  /** The folder this device keeps its secret key in: `$BLINDAPI_HOME`, or `~/.blindapi`. */
  home?: string;
  /** A store of the program's own (a database, Redis, a bucket) in place of the folder, for a
   * machine whose disk is not kept: everything in it is sealed with `storeKey` (see
   * `OwnStore`). A `MemoryStore` keeps nothing between runs, and a `FolderStore` is a folder;
   * a `MemoryStore` is sealed as well where a `storeKey` is given (a folder takes none), and a
   * class made from either, or one with a method of its own put in, is a store of the
   * program's own. */
  store?: OwnStore | MemoryStore | FolderStore;
  /** The key everything in a store of the program's own is sealed with: 32 random bytes, in
   * hexadecimal or base64. Without it, `$BLINDAPI_STORE_KEY`. Keep it where the program's
   * other secrets are, never in the store. */
  storeKey?: string;
  /** Leave a session this client opened as it is when the program ends. Without this the
   * client ends it then, so that its machine does not run on for the idle minutes. */
  leaveSessionAtExit?: boolean;
  /** Whether to show on standard error how far things are while a call is running: each step
   * with its time, and a bar. Without this it shows only where `BLINDAPI_PROGRESS=1` is in the
   * environment and standard error is a terminal; otherwise the client writes nothing by itself
   * apart from a sign-in's address and code. */
  progress?: boolean;
}

/** The program's one display: its clients write to the same terminal. */
let display: Live | undefined;
const variable = (name: string) => process.env[name];

let nobodyThere = false;

/** A frame on standard error. Where that is gone (a pipe whose other end was closed), nothing
 * more is drawn and the program's work goes on: Node would end the program for it otherwise.
 * What the program itself writes there is its own, and so is what becomes of it. */
function shown(frame: string): void {
  if (nobodyThere) return;
  const gone = () => (nobodyThere = true);
  process.stderr.once('error', gone);
  // (The error is told after this is.)
  process.stderr.write(frame, () => setImmediate(() => process.stderr.off('error', gone)));
}

/** The display for a client with these options, if it is to have one. */
function shows(options: BlindAPIOptions): (wasm: Wasm) => Live | undefined {
  return (wasm) => {
    if (!(options.progress ?? wasm.showsByItself(process.stderr.isTTY === true, variable))) return undefined;
    display ??= new Live(new wasm.Display(variable), {
      columns: () => process.stderr.columns || 80,
      write: shown,
    });
    return display;
  };
}

/** The sessions to end with the program, by their ids, each with what ends it. They are held
 * for as long as they are open: a program may have let go of its client long before it ends,
 * and the client be gone with the memory it took. */
const endedWithProgram = new Map<string, Sessions>();
let listening = false;

/** How often the end of a session is tried with the program before it is left to end by
 * itself after its idle minutes. */
const END_TRIES = 3;
const tries = new Map<string, number>();
let ending: Promise<Ended> | undefined;
let givenUp = false;

/** `ended` once no session of the program's is open, `trying` while one may still be, and
 * `failed` once one was given up on. */
type Ended = 'ended' | 'trying' | 'failed';

/** The program has nothing left to do: one try to end each session its clients opened, one
 * call at a time. A session is forgotten only once it is over, or once it was tried
 * `END_TRIES` times, or with `final` (at `beforeExit`, which Node does not reliably come back
 * to after a failed request) after this one try. */
function endAll(final = false): Promise<Ended> {
  ending ??= (async (): Promise<Ended> => {
    for (const [id, sessions] of [...endedWithProgram]) {
      const tried = (tries.get(id) ?? 0) + 1;
      const last = final || tried >= END_TRIES;
      // (Said once, when it is given up on.)
      const over = await sessions.endWithProgram(last);
      if (!over && !last) {
        tries.set(id, tried);
        continue;
      }
      givenUp ||= !over;
      endedWithProgram.delete(id);
      tries.delete(id);
    }
    if (endedWithProgram.size) {
      listen();
      return 'trying';
    }
    return givenUp ? 'failed' : 'ended';
  })().finally(() => (ending = undefined));
  return ending;
}

/** One listener, however many clients there are and sessions they open. */
function listen(): void {
  if (listening) return;
  listening = true;
  process.once('beforeExit', () => {
    listening = false;
    void endAll(true);
  });
}

function endWithProgram(sessions: Sessions, opened: Session | undefined): void {
  for (const [id, held] of endedWithProgram) if (held === sessions) endedWithProgram.delete(id);
  if (!opened) return;
  endedWithProgram.set(opened.id, sessions);
  listen();
}

/** The uploads of keys that go on beside the programs' work unasked for, each with whether the
 * program stays for it (its client shows how far things are) and what was done about it. */
const uploads = new Map<Promise<unknown>, Beside & { stays: boolean; ends: boolean; said?: boolean; stopped?: boolean }>();
const LOOK_MS = 200;
/** This many looks in a row have to find nothing but uploads. */
const LOOKS = 5;

/**
 * Whether uploads of keys are all that keeps the program running. Such an upload can take
 * many minutes, and `beforeExit` comes only when it is over; the session of a program that
 * has done its work is not to stay open, and its machine to run, for that long.
 *
 * Node says what keeps a program running: a socket for each request on its way, and anything
 * of the program's own, such as a timer, a server, a file being read, a process it started or
 * its input. Its two outputs are in the list too, whenever they are a terminal or a pipe.
 */
function onlyUploading(): boolean {
  // Asked for first: an output is in the list from its first use on.
  const outputs = [process.stdout, process.stderr];
  const terminals = outputs.filter((output) => output.isTTY).length;
  const pipes = outputs.filter((output) => !output.isTTY && (output as unknown) instanceof Socket).length;
  const most: Record<string, number> = { TCPSocketWrap: uploads.size, TTYWrap: terminals, PipeWrap: pipes };
  const seen: Record<string, number> = {};
  for (const what of process.getActiveResourcesInfo()) seen[what] = (seen[what] ?? 0) + 1;
  return Object.entries(seen).every(([what, count]) => (what in most ? count <= most[what]! : /^((TCP)?Connect|TLS|SimpleWrite|Write|Shutdown|GetAddrInfoReq)Wrap$/.test(what)));
}

/**
 * While keys go up beside the program's work: once that is all there is, the sessions are
 * ended. Where the program asked to see its progress it stays until the upload is through;
 * where it reads `device.rest` it may be waiting for it, and is left to; elsewhere the upload
 * is stopped at its next request, and the program ends by itself once that is out. What has
 * arrived stays either way. Nothing here ends the program: what it awaits, its `finally`
 * blocks and its `beforeExit` all run. A client that leaves its session open (`ends` false)
 * has its uploads looked after the same way, and no session ended or said to be.
 */
function endBefore(beside: Beside, stays: boolean, ends: boolean): void {
  uploads.set(beside.upload, { ...beside, stays, ends });
  if (uploads.size === 1) {
    let looks = 0;
    let looking: NodeJS.Timeout | undefined = undefined;
    let busy = false;
    looking = setInterval(async () => {
      if (!uploads.size) return clearInterval(looking);
      if (busy) return;
      // An upload the program awaits is work of the program's: it is not at its end.
      looks = onlyUploading() && ![...uploads.values()].some((one) => one.awaited()) ? looks + 1 : 0;
      if (looks < LOOKS) return;
      busy = true;
      try {
        // (A session that could not be ended is tried again at the next look.)
        const ended = await endAll();
        if (ended === 'trying') return;
        // Each upload as it is now: one may have finished, or the program found work meanwhile.
        if (!onlyUploading() || [...uploads.values()].some((one) => one.awaited())) return void (looks = 0);
        for (const one of uploads.values()) {
          if (one.stays) {
            // "The session has ended" only where it has, and where the client ends it at all.
            if (!one.said && ended === 'ended' && one.ends) one.say();
            one.said = true;
          } else if (!one.stopped) {
            one.stopped = true;
            one.stop();
          }
        }
      } finally {
        busy = false;
      }
    }, LOOK_MS);
    looking.unref();
  }
  void beside.upload.then((settled) => {
    // Said where the stop cut it short, and not where it was through all the same.
    if (uploads.get(beside.upload)?.stopped && (settled as { outcome?: string }).outcome === 'failed') beside.cutShort();
    uploads.delete(beside.upload);
  });
}

/** The uploads that are not through yet, each with what says so if the program ends now. */
const unfinished = new Map<Promise<unknown>, () => void>();
let saysAtExit = false;

/** A program that is ended with `process.exit()`, as Node's own prompt is by `.exit` and
 * Ctrl-D, waits for nothing: one line then says that keys were still going up. */
function sayIfCutShort(upload: Promise<unknown>, cutShort: () => void): void {
  unfinished.set(upload, cutShort);
  void upload.finally(() => unfinished.delete(upload));
  if (saysAtExit) return;
  saysAtExit = true;
  process.on('exit', () => new Set(unfinished.values()).forEach((say) => say()));
}

/** What finding out about the program's store came to, or false where that threw: what a
 * store's getter throws is its own, and may hold anything, so none of it is passed on. */
function looked(what: () => boolean): boolean {
  try {
    return what();
  } catch {
    return false;
  }
}

/** The package's store class `store` is as the package made it (recorded when it was made, so no
 * wrapper or class made from it passes, and nothing of the program's runs to find out), with
 * nothing of its own put in since, or `undefined`. */
function ours(store: object): typeof MemoryStore | typeof FolderStore | undefined {
  if (!madeHere.has(store)) return undefined;
  const methods = ['get', 'put', 'putNew', 'remove', 'update', 'room', 'compareAndSet'];
  if (methods.some((method) => Object.hasOwn(store, method))) return undefined;
  return store instanceof FolderStore ? FolderStore : MemoryStore;
}

/** One of the package's stores through the package's own methods, whatever is done to the
 * object later. */
function bound(store: MemoryStore | FolderStore, kind: typeof MemoryStore | typeof FolderStore): Store {
  const own = kind.prototype as unknown as Store;
  return {
    get: own.get.bind(store),
    put: own.put.bind(store),
    putNew: own.putNew.bind(store),
    remove: own.remove.bind(store),
    update: own.update.bind(store),
    ...(own.room && { room: own.room.bind(store) }),
  };
}

/** Where a client keeps its things: the folder, a store of the package's, or the program's
 * own store, which the library seals (`OwnStore`). */
function place(store: BlindAPIOptions['store'], home: string | undefined, storeKey: string | undefined): Store | Sealing {
  // (Given and empty is a mistake, never a reason to take the environment's.)
  if (storeKey !== undefined && !storeKey.trim()) throw new UnusableError('storeKey is empty: pass the store key, or leave it out');
  if (store === undefined) {
    if (storeKey !== undefined) throw new UnusableError('a storeKey is for a store of your own: pass the store too');
    const folder = new FolderStore(home);
    return bound(folder, FolderStore);
  }
  // The package's own stores as they are, and only those, keep things unsealed; a store key
  // given is never left unused, and a class made from one, or one with a method of its own put
  // in, is a store of the program's.
  const kind = ours(store);
  if (kind === FolderStore && storeKey !== undefined) throw new UnusableError('a FolderStore is a folder, which keeps things as they are: a storeKey is for a store of your own');
  if (kind !== undefined && storeKey === undefined) return bound(store as MemoryStore | FolderStore, kind);
  // (A store whose very kind can't be asked is no store; nor one without the four.)
  const asked = looked(() => (Object.getPrototypeOf(store), true));
  if (!asked || !['get', 'put', 'remove', 'compareAndSet'].every((method) => looked(() => typeof (store as unknown as Record<string, unknown>)[method] === 'function'))) {
    throw new TypeError("a store has to have get, put, remove and compareAndSet. compareAndSet keeps a thing only if what is there is what was read, in one step: a key's count depends on it");
  }
  const fromEnvironment = storeKey === undefined ? process.env.BLINDAPI_STORE_KEY : undefined;
  if (fromEnvironment !== undefined && !fromEnvironment.trim()) throw new UnusableError('BLINDAPI_STORE_KEY is set but empty: put the store key in it, or unset it');
  const key = storeKey ?? fromEnvironment;
  if (!key) {
    throw new UnusableError(
      'a store needs a store key (storeKey, or BLINDAPI_STORE_KEY), the key everything in it is sealed with: 32 random bytes in hexadecimal (node -e "console.log(crypto.randomBytes(32).toString(\'hex\'))")',
    );
  }
  return { own: store as OwnStore, key };
}

/**
 * A BlindAPI account, on this device.
 *
 * Then a namespace a model, such as `client.tacet`: its first request sets this device up for it.
 */
export class BlindAPI extends Client {
  constructor({ apiKey, storeKey, ...options }: BlindAPIOptions) {
    // (An empty one, as from a secret that was not set, is a mistake, never a reason to sign
    // with whatever the environment has.)
    if (apiKey !== undefined && !apiKey.trim()) throw new UnusableError('apiKey is empty: pass a key, or leave it out');
    if (options.token !== undefined && !options.token.trim()) throw new UnusableError('token is empty: pass a token, or leave it out');
    if (apiKey !== undefined && options.token !== undefined) throw new UnusableError('pass apiKey or token, not both');
    if (options.store && options.home !== undefined) throw new UnusableError('pass home or store, not both');
    // (Set and empty is a mistake as well, where it would be used; unset is not.)
    const fromEnvironment = apiKey === undefined && options.token === undefined ? process.env.BLINDAPI_API_KEY : undefined;
    if (fromEnvironment !== undefined && !fromEnvironment.trim()) throw new UnusableError('BLINDAPI_API_KEY is set but empty: put a key in it, or unset it');
    // What the program passes comes first, then `$BLINDAPI_API_KEY`, then `$BLINDAPI_TOKEN`, as
    // in the Python package.
    const key = apiKey ?? fromEnvironment;
    const fromTokens = options.token === undefined && key === undefined ? process.env.BLINDAPI_TOKEN : undefined;
    if (fromTokens !== undefined && !fromTokens.trim()) throw new UnusableError('BLINDAPI_TOKEN is set but empty: put a token in it, or unset it');
    const token = key ?? options.token ?? fromTokens;
    if (token !== undefined && token !== token.trim()) throw new UnusableError('the API key or token has spaces around it: check how it was copied');
    // Whether this client shows how far things are: a program stays for its keys only then.
    const showing = shows(options);
    let shown = false;
    super({ ...options, token, store: place(options.store, options.home, storeKey) }, load, {
      deviceName: hostname() || 'a Node program',
      asKey: key !== undefined,
      // A prompt for the person, on standard error, and never a log line: a sign-in is not
      // wanted in a log that is kept.
      showOffer: (offer) => void process.stderr.write(`${describeOffer(offer)}\n`),
      uploading: (beside) => {
        sayIfCutShort(beside.upload, beside.cutShort);
        // Looked after whether or not the client leaves its session open at the end.
        endBefore(beside, shown, !options.leaveSessionAtExit);
      },
      shows: (wasm) => {
        const live = showing(wasm);
        shown = live !== undefined;
        return live;
      },
    });
    if (!options.leaveSessionAtExit) {
      // What is held is what ends the session, and not this client.
      const { sessions } = this;
      sessions.changed = (opened) => endWithProgram(sessions, opened);
    }
  }
}
