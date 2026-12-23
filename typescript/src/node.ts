// The package for Node (and for Deno and Bun, which read files the same way): the client
// with a folder for its store and the WebAssembly module read from the package's own files.

import { randomBytes } from 'node:crypto';
import { constants } from 'node:fs';
import { chmod, link, mkdir, open, readFile, rename, rm, stat } from 'node:fs/promises';
import { Socket } from 'node:net';
import { homedir, hostname } from 'node:os';
import path from 'node:path';

import init, * as wasm from '../wasm/blindapi_wasm.js';
import { Client, describeOffer } from './client.js';
import type { ClientOptions } from './client.js';
import { StoreError } from './errors.js';
import type { Session, Sessions } from './sessions.js';
import type { Store } from './store.js';
import type { Wasm } from './native.js';

export * from './index.js';

let loaded: Promise<Wasm> | undefined;

function load(): Promise<Wasm> {
  loaded ??= readFile(new URL('../wasm/blindapi_wasm_bg.wasm', import.meta.url))
    .then((module_or_path) => init({ module_or_path }))
    .then(() => wasm);
  return loaded;
}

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
    if (!this.#made) {
      await mkdir(this.path, { recursive: true, mode: 0o700 });
      await chmod(this.path, 0o700);
      this.#made = true;
    }
    return path.join(this.path, name);
  }

  async #write(file: string, bytes: Uint8Array, flags: number): Promise<void> {
    const handle = await open(file, flags, 0o600);
    try {
      await handle.writeFile(bytes);
      await handle.sync();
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
    await rename(beside, file);
  }

  async putNew(name: string, bytes: Uint8Array): Promise<void> {
    await this.#write(await this.#file(name), bytes, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL);
  }

  async remove(name: string): Promise<void> {
    await rm(await this.#file(name), { force: true });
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
      uploading: options.leaveSessionAtExit ? undefined : endBefore,
    });
    if (!options.leaveSessionAtExit) {
      // What is held is what ends the session, and not this client.
      const { sessions } = this;
      sessions.changed = (opened) => endWithProgram(sessions, opened);
    }
  }
}
