// The package for Node (and for Deno and Bun, which read files the same way): the client
// with a folder for its store and the WebAssembly module read from the package's own files.

import { randomBytes } from 'node:crypto';
import { constants } from 'node:fs';
import { chmod, link, mkdir, open, readFile, rename, rm, stat, statfs } from 'node:fs/promises';
import { Socket } from 'node:net';
import { homedir, hostname } from 'node:os';
import path from 'node:path';

import { Client, describeOffer } from './client.js';
import type { ClientOptions } from './client.js';
import { StoreError } from './errors.js';
import { Live } from './live.js';
import type { Session, Sessions } from './sessions.js';
import { notKept } from './store.js';
import type { Room, Store } from './store.js';
import type { Wasm } from './native.js';
import { load } from './read-module.js';

export * from './index.js';

/**
 * A folder as a device's store. The folder is its owner's alone (mode 0700) and so is every
 * file in it (0600); the secret key is written once and never written over. It is the
 * folder the Python library and the `blindapi` program keep: one serves all three.
 */
export class FolderStore implements Store {
  readonly path: string;
  #made = false;

  /** `folder` is `$BLINDAPI_HOME`, or `~/.blindapi`, unless given. */
  constructor(folder?: string) {
    this.path = path.resolve(folder ?? process.env.BLINDAPI_HOME ?? path.join(homedir(), '.blindapi'));
  }

  async #file(name: string): Promise<string> {
    if (!/^[A-Za-z0-9_-][A-Za-z0-9._-]*$/.test(name)) {
      throw new StoreError(`${JSON.stringify(name)} is not a name this folder keeps things under`);
    }
    await this.#folder();
    return path.join(this.path, name);
  }

  async #folder(): Promise<void> {
    if (this.#made) return;
    await mkdir(this.path, { recursive: true, mode: 0o700 });
    await chmod(this.path, 0o700);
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
    try {
      return new Uint8Array(await readFile(await this.#file(name)));
    } catch (failure) {
      if ((failure as NodeJS.ErrnoException).code === 'ENOENT') return undefined;
      throw failure;
    }
  }

  async put(name: string, bytes: Uint8Array): Promise<void> {
    const file = await this.#file(name);
    // Whole or not at all: written beside it, then moved into its place.
    const beside = path.join(this.path, `.${name}.new`);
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
    return statfs(this.path).then(
      ({ bavail, bsize }) => ({ free: bavail * bsize, place: this.path, setting }),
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
        const next = change(await this.get(name));
        if (next === undefined) return;
        if (!(await lock.isHeld())) continue;
        await this.put(name, next);
        return;
      } finally {
        await lock.letGo();
      }
    }
  }

  /** Take the lock of `name`, waiting for whoever holds it. */
  async #lock(name: string): Promise<{ isHeld(): Promise<boolean>; letGo(): Promise<void> }> {
    const lock = path.join(this.path, `.${name}.node-lock`);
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
  /** The folder this device keeps its secret key in: `$BLINDAPI_HOME`, or `~/.blindapi`. */
  home?: string;
  /** Where the device keeps its things, instead of a folder. */
  store?: Store;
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

/** The program has nothing left to do: one try to end the sessions its clients opened.
 * Whether none is left open. */
async function endAll(): Promise<boolean> {
  listening = false;
  const open = new Set(endedWithProgram.values());
  endedWithProgram.clear();
  return (await Promise.all([...open].map((sessions) => sessions.endWithProgram()))).every(Boolean);
}

/** One listener, however many clients there are and sessions they open. */
function endWithProgram(sessions: Sessions, opened: Session | undefined): void {
  for (const [id, held] of endedWithProgram) if (held === sessions) endedWithProgram.delete(id);
  if (!opened) return;
  endedWithProgram.set(opened.id, sessions);
  if (listening) return;
  listening = true;
  process.once('beforeExit', () => void endAll());
}

/** The uploads of keys that go on beside the programs' work, and what says a line for each. */
const uploads = new Map<Promise<unknown>, () => void>();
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

/** While keys go up beside the program's work: once that is all there is, the sessions are
 * ended, and the program ends when the upload does. */
function endBefore(upload: Promise<unknown>, say: () => void): void {
  uploads.set(upload, say);
  if (uploads.size === 1) {
    let looks = 0;
    const looking = setInterval(async () => {
      if (!uploads.size) return clearInterval(looking);
      looks = onlyUploading() ? looks + 1 : 0;
      if (looks !== LOOKS || !(await endAll())) return;
      // Once for each upload, whatever the program does after it.
      for (const [upload, say] of uploads) {
        say();
        uploads.set(upload, () => undefined);
      }
    }, LOOK_MS);
    looking.unref();
  }
  void upload.finally(() => uploads.delete(upload));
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

/**
 * A BlindAPI account, on this device.
 *
 * Then a namespace a model, such as `client.tacet`: its first request sets this device up for it.
 */
export class BlindAPI extends Client {
  constructor(options: BlindAPIOptions) {
    // `$BLINDAPI_TOKEN` signs a program that was given no token, as in the Python package.
    const token = options.token ?? (process.env.BLINDAPI_TOKEN || undefined);
    super({ ...options, token, store: options.store ?? new FolderStore(options.home) }, load, {
      deviceName: hostname() || 'a Node program',
      // A prompt for the person, on standard error, and never a log line: a sign-in is not
      // wanted in a log that is kept.
      showOffer: (offer) => void process.stderr.write(`${describeOffer(offer)}\n`),
      uploading: (upload, say, cutShort) => {
        sayIfCutShort(upload, cutShort);
        if (!options.leaveSessionAtExit) endBefore(upload, say);
      },
      shows: shows(options),
    });
    if (!options.leaveSessionAtExit) {
      // What is held is what ends the session, and not this client.
      const { sessions } = this;
      sessions.changed = (opened) => endWithProgram(sessions, opened);
    }
  }
}
