// The client a developer makes: an account on the service, this device, and a namespace a
// model.

import type * as Module from '../wasm/blindapi_wasm.js';
import { Amber } from './amber.js';
import { Cascade } from './cascade.js';
import { Device } from './device.js';
import type { SetupProgress } from './device.js';
import { UnusableError } from './errors.js';
import { Heron } from './heron.js';
import { Log } from './log.js';
import type { LogLevel, Logger } from './log.js';
import { Devices } from './native.js';
import type { LendWorkers, LoadWasm, Sealing, Shown, Shows } from './native.js';
import { Scribe } from './scribe.js';
import { Sessions } from './sessions.js';
import type { Session, Surroundings } from './sessions.js';
import type { Store } from './store.js';
import { Tacet } from './tacet.js';

/** A page as the service records it: sizes, times and seconds of computing, never its contents. */
export interface PageRecord {
  id: string;
  state: string;
  ciphertexts: number;
  size: number;
  replyCiphertexts: number;
  replySize: number | null;
  /** Seconds of computing, where the service says. */
  computeSeconds: number | null;
  /** The streams its ciphertexts carried (a ciphertext carries one or two), once it is done. */
  streams: number | null;
  createdAt: string;
  finishedAt: string | null;
}

interface PageJson {
  id: string;
  state: string;
  ciphertexts: number;
  size: number;
  reply_ciphertexts: number;
  reply_size?: number | null;
  compute_seconds?: number | null;
  streams?: number | null;
  created_at: string;
  finished_at?: string | null;
}

/** What the account's pages have used: totals, and the last finished pages, newest first. */
export interface Usage {
  /** `streams` is what was served: a stream is 64 tokens of a page or one part of a text. */
  totals: { pages: number; ciphertexts: number; streams: number | null; computeSeconds: number | null };
  pages: PageRecord[];
}

/**
 * What to show a person so that they can sign this device in from a browser: the page to
 * open, on the service itself, and the short code that page shows too. What the sign-in is
 * given for is held inside and is in nothing a program can read.
 */
export class SignInOffer {
  /** The page to open, on this computer or any other. */
  readonly address: string;
  /** The code the page shows too: allow the sign-in only if they are the same. */
  readonly code: string;
  /** The same page with the code already in it, where the service gives one. */
  readonly addressWithCode?: string;
  /** Seconds the code works for. */
  readonly expiresIn: number;
  readonly #held: Module.SignInOffer;

  /** @internal */
  constructor(held: Module.SignInOffer) {
    this.address = held.address;
    this.code = held.code;
    this.addressWithCode = held.addressWithCode ?? undefined;
    this.expiresIn = held.expiresIn;
    this.#held = held;
  }

  /** @internal The module's own offer, which is what a sign-in is finished with. */
  static held(offer: SignInOffer): Module.SignInOffer {
    return offer.#held;
  }
}

/** How a sign-in came out, for showing: the account and until when, as the service states them. */
export interface SignedIn {
  account: string;
  expiresAt: string;
  /** Something left to do, in a sentence: this device's sign-in from before could not be ended. */
  note?: string;
}

/** What a sign-in's address and code are said with, to a person: one line. */
export function describeOffer(offer: SignInOffer): string {
  const minutes = Math.ceil(offer.expiresIn / 60);
  return (
    `To sign this device in, open ${offer.addressWithCode ?? offer.address} in a browser, on this computer or any other, and sign in there. ` +
    `The page shows a code: allow the sign-in only if it is ${offer.code}. No password is typed here. ` +
    `The code works for ${minutes} minutes; waiting for the browser.`
  );
}

export interface ClientOptions {
  /** The service's address. */
  baseUrl: string;
  /** What signs the account's calls, for a program that keeps it itself. Without it the
   * sign-in the store keeps is used (`signIn`). Keep a token as you would a password. */
  token?: string;
  /** Where this device keeps its secret key and the rest: a store of the package's, or one of
   * the program's own with the key the library seals everything in it with. */
  store: Store | Sealing;
  /** Sends every request instead of the global `fetch`. */
  fetch?: typeof globalThis.fetch;
  /** Send the device's keys in one upload even where the service takes them in two (a
   * smaller first one, after which the device is ready). */
  keysAtOnce?: boolean;
  /** Hears of each stage when a model's first request sets this device up for it, as
   * `device.setUp`'s `onProgress` does (`onSetUp: (progress) => console.log(describeProgress(progress))`). */
  onSetUp?: (progress: SetupProgress) => void;
  /** Hears of every change of a session a request opens for itself, such as waiting for a
   * machine, and every half minute or so of the time that is left (`onSession: (session) => console.log(session.describe())`). */
  onSession?: (session: Session) => void;
  /** Where the client says what it is doing: `console`, or any logger with `debug`, `info`,
   * `warn` and `error`. Without one it logs nothing. */
  logger?: Logger;
  /** The least a line must be to go to `logger`: `info` (the default) is the stages of a
   * first run and of a session, `debug` adds every request with its status and time, `warn`
   * only what the library went on from by itself. No level says a key, the token, the text
   * sent or anything that comes back. */
  logLevel?: LogLevel;
}

/** What differs between where the client runs, besides how the module is read. */
export interface Surrounds {
  /** What this device calls itself on the sign-in page, unless the caller says. */
  deviceName: string;
  /** Shows a sign-in's address and code to the person when the caller gave no `onOffer`;
   * where there is no such place (a page, whose console nobody reads), `onOffer` is needed. */
  showOffer?: (offer: SignInOffer) => void;
  /** What makes the device's keys beside the client, where there is such a thing: a page's
   * web workers. They are handed the secret key. */
  workers?: LendWorkers;
  /** Told of every upload of keys that goes on beside the client's work, unasked for (not one a
   * caller waits for, as `setUp`'s `rest: 'wait'` and `sendRest` are). */
  uploading?: (beside: Beside) => void;
  /** The display of how far things are, where a person watches. */
  shows?: Shows;
  /** Why an API key is refused here, where it is (in a page anybody can read it). */
  keyRefused?: string;
  /** Whether the token was given as an API key, which it then has to be. */
  asKey?: boolean;
}

/** An upload of keys beside the client's work, as the client's surroundings are told of it. */
export interface Beside {
  upload: Promise<unknown>;
  /** Says, once the program's sessions have ended, that it stays for the upload (the
   * library's sentence), and shows the upload where there is a display. */
  say: () => void;
  /** Says that the upload is cut short (the library's sentence): the program ends first. */
  cutShort: () => void;
  /** Stops the upload at its next request; what has arrived stays. */
  stop: () => void;
  /** Whether the program has read `device.rest` for it, and so may be waiting for it. */
  awaited: () => boolean;
}

/** The model whose device makes the account's own calls, which are no model's. */
const ACCOUNT = 'scribe';

/**
 * The client with nothing decided about where it runs: `node.ts` and `browser.ts` do that.
 *
 * Nothing has to be set up by hand: the first request to a model sets this device up for it
 * (its keys are made here and sent once). At a terminal, a Node program shows what a call waits
 * for while it runs (a one-time set-up of this device, a machine being started for a session).
 * A program that keeps a log gives the client a `logger` (`console` fits), which gets the same in
 * lines, or hears it through `onSetUp` and `onSession`.
 *
 * Some jobs are offered as two models, the fast one beside the accurate one:
 * `client.tacet.fast`, `client.heron.fast` and `client.cascade.fast` have the calls of the
 * namespace they are in. A session is with one model, so end the open one
 * (`client.sessions.end()`) before turning to the other.
 *
 * A request opens a session, and an open session keeps a machine running: call
 * `await client.close()` (or `client.sessions.end()`) when you are done.
 */
export class Client {
  readonly baseUrl: string;
  /** This device: its keys, and setting it up ahead of time. */
  readonly device: Device;
  readonly sessions: Sessions;
  /** Scribe: a browser agent that fills in the forms of a page. */
  readonly scribe: Scribe;
  /** Tacet: finds personal and health information in a text. */
  readonly tacet: Tacet;
  /** Heron: finds the named entities in a text. */
  readonly heron: Heron;
  /** Cascade: sorts a text into labels of your own. */
  readonly cascade: Cascade;
  /** Amber: a text's embedding, for searching and comparing texts by meaning. */
  readonly amber: Amber;
  readonly #devices: Devices;
  readonly #surrounds: Surrounds;

  constructor(options: ClientOptions, load: LoadWasm, surrounds: Surrounds) {
    this.baseUrl = options.baseUrl.replace(/\/+$/, '');
    this.#surrounds = surrounds;
    const send = options.fetch ?? globalThis.fetch.bind(globalThis);
    const log = new Log(options.logger, options.logLevel);
    this.#devices = new Devices(this.baseUrl, options.store, load, send, options.token, options.keysAtOnce ?? false, log, surrounds.workers, surrounds.shows, surrounds.keyRefused, surrounds.asKey);
    const { uploading } = surrounds;
    const cutShort = () => this.#devices.cutShort();
    // The module is there by the time any keys are sent.
    const stillSending = async (upload: Promise<unknown>) => {
      log.say('info', 'blindapi.session', (await this.#devices.wasm()).stillSending());
      const live = await this.#devices.live();
      if (!live) return;
      live.shown.staying();
      await live.during(() => upload);
    };
    this.device = new Device(this.#devices, options.onSetUp, uploading && ((upload, awaited, stop) => uploading({ upload, say: () => void stillSending(upload), cutShort, stop, awaited })));
    this.sessions = new Sessions(this.#devices);
    const around: Surroundings = {
      devices: this.#devices,
      firstRun: (model) => this.device.firstRun(model),
      mended: (model, code) => this.device.mended(model, code),
      onSession: options.onSession,
      answered: (model) => this.device.answered(model),
      opened: async (session, model) => {
        this.sessions.openedBy = model;
        const before = this.sessions.opened;
        this.sessions.opened = session;
        if (before?.id === session.id) return;
        // Said once a session, beside the library's own "ready": an open session keeps a
        // machine running.
        if (session.howToEnd !== undefined) log.say('info', 'blindapi.session', session.howToEnd);
        await this.device.lookAhead(model);
      },
    };
    this.scribe = new Scribe(around);
    this.tacet = new Tacet(around);
    this.heron = new Heron(around);
    this.cascade = new Cascade(around);
    this.amber = new Amber(around);
  }

  /**
   * End the session a request of this client opened, if it is still open. An open session
   * keeps a machine running until it has been idle for some minutes; this ends it now. The
   * device stays set up and the account signed in: the client can be used again, and its
   * next request opens a new session. `await using client = new BlindAPI(...)` does this on
   * the way out of its block.
   */
  async close(): Promise<void> {
    // (A client that opened nothing has nothing to end, and asks nothing.)
    if (!this.sessions.opened) return;
    // Signed out with a session it could not end then: it can't now either, with nothing to sign
    // the call; that is said, and the session ends by itself after some idle minutes.
    if ((await this.#devices.account()) === undefined) {
      this.#devices.log.say('warn', 'blindapi.session', 'the session this client opened was not ended before it signed out, and nothing signs the call now: it ends by itself after a few idle minutes');
      return void (this.sessions.opened = undefined);
    }
    await this.sessions.endWhatWasOpened();
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }

  /** The token that signs this client's calls, as far as the client knows yet: the one it
   * was given, or after its first call the one the store keeps. */
  get token(): string | undefined {
    return this.#devices.token;
  }

  /** Whether the client is signed in, as far as it knows yet (see `token`); `isSignedIn()`
   * looks at what the store keeps first. */
  get signedIn(): boolean {
    return this.#devices.token !== undefined;
  }

  /** Whether this device is signed in: with the token the client was given, or with the
   * sign-in its store keeps for this service (`signIn`, or in a folder the `blindapi`
   * program's or the Python package's). Asks the service nothing. */
  async isSignedIn(): Promise<boolean> {
    return (await this.#devices.account()) !== undefined;
  }

  /**
   * Sign this device in, from a browser. No password is typed or seen here.
   *
   * The service gives an address and a short code. `onOffer` is called with them
   * (`offer.addressWithCode` or `offer.address` is the page to open, on this computer or
   * any other; `offer.code` is the code the page shows too, to check before allowing).
   * Without it, in Node, they are in the display at a terminal, or else written on standard
   * error (`describeOffer`'s line), as a prompt and never as a log line; in a page `onOffer` is needed. Then this waits while
   * you sign in on that page and allow the sign-in there, for as long as the code works.
   *
   * `name` is what the page calls this device. With `keep` (the default) the sign-in is
   * kept in the client's store, so that the next client of the store is signed in (in a
   * folder, the `blindapi` program and the Python package too). A sign-in nobody allowed
   * in time, or that was refused on the page, throws `RefusedError` (`sign_in_expired`,
   * `sign_in_refused`).
   */
  async signIn(options: { onOffer?: (offer: SignInOffer) => void; name?: string; keep?: boolean } = {}): Promise<SignedIn> {
    const live = options.onOffer ? undefined : await this.#devices.live();
    if (live) {
      return live.during(async () => {
        const offer = await this.#beginSignIn(options.name, 'running');
        // The library's display has the address and the code, for as long as they are waited
        // for. Where it has no room for them they are written as they are without it.
        if (!live.now()) this.#surrounds.showOffer?.(offer);
        return this.#finishSignIn(offer, options, 'running');
      });
    }
    const show = options.onOffer ?? this.#surrounds.showOffer;
    if (!show) throw new UnusableError('give signIn an onOffer: it is what shows the address and the code to the person');
    const offer = await this.beginSignIn({ name: options.name });
    show(offer);
    return this.finishSignIn(offer, { keep: options.keep });
  }

  /** The first half of `signIn`, for a program that shows the address and the code its own
   * way: what to show. Nothing is signed in until `finishSignIn`. */
  beginSignIn(options: { name?: string } = {}): Promise<SignInOffer> {
    return this.#beginSignIn(options.name, 'nowhere');
  }

  async #beginSignIn(name = this.#surrounds.deviceName, shown: Shown): Promise<SignInOffer> {
    return new SignInOffer(await this.#devices.run(ACCOUNT, (device) => device.beginSignIn(name), 'sign-in', shown));
  }

  /** The second half: wait until the sign-in was allowed in a browser. `onWait` hears,
   * every few seconds, how many seconds the code still works for; what it throws ends the
   * wait. */
  finishSignIn(offer: SignInOffer, options: { onWait?: (secondsLeft: number) => void; keep?: boolean } = {}): Promise<SignedIn> {
    return this.#finishSignIn(offer, options, 'nowhere');
  }

  async #finishSignIn(offer: SignInOffer, options: { onWait?: (secondsLeft: number) => void; keep?: boolean }, shown: Shown): Promise<SignedIn> {
    const devices = this.#devices;
    // On a device of its own: the wait is minutes, and nothing else waits behind it.
    const [account, expiresAt, token] = (await devices.run(
      ACCOUNT,
      async (device) => [...((await device.finishSignIn(SignInOffer.held(offer), options.onWait)) as [string, string]), device.token()],
      'sign-in',
      shown,
    )) as [string, string, string | undefined];
    if (token === undefined) throw new UnusableError('the sign-in was finished and the device has no token');
    // (What the service hands back is taken only if it may be taken here: no API key in a page.)
    const refused = await devices.refused(token);
    if (refused) {
      // (The device that finished the sign-in holds it: it goes, with the others.)
      devices.sign(undefined);
      throw new UnusableError(refused);
    }
    devices.sign(token);
    const note = (options.keep ?? true) ? await devices.keepAccount() : undefined;
    return { account, expiresAt, ...(note !== undefined && { note }) };
  }

  /** End this sign-in on the service's side and forget it in the store, after the session the
   * client opened, which `close()` then has no more to end. The secret key stays on the device. A client signed with an API key only stops using it: the key stays
   * valid for other programs (it is revoked in the app), and the store is left as it is. */
  async signOut(): Promise<void> {
    // Nobody signed in, or signed out already: nothing to end, and nothing kept is touched.
    const token = await this.#devices.account();
    if (token === undefined) return;
    // A credential that is not taken here leaves everything as it is, the kept sign-in too.
    const refused = await this.#devices.refused(token);
    if (refused) throw new UnusableError(refused);
    // Each step runs whatever the one before came to, and the first that failed is thrown after:
    // the session this client opened ends first, while the client can still end it (one that
    // can't ends by itself after some idle minutes), then the sign-in on the service's side,
    // then what is kept of it here, and the client is signed out in any case.
    const failures: unknown[] = [];
    const step = (work: () => Promise<unknown>) => work().then(undefined, (failure: unknown) => void failures.push(failure));
    await step(() => this.sessions.endWhatWasOpened());
    if (await this.#devices.signedWithKey()) this.#devices.sign(undefined);
    else {
      await step(() => this.#devices.run(ACCOUNT, (device) => device.signOut(), 'account'));
      await step(() => this.#devices.forgetAccount());
    }
    if (failures.length) throw failures[0];
  }

  /** What the account's pages have used: counts, sizes and seconds of computing. */
  async usage(): Promise<Usage> {
    const given = JSON.parse(await this.#devices.run<string>(ACCOUNT, (device) => device.usage(), 'account')) as {
      totals: { pages: number; ciphertexts: number; streams?: number | null; compute_seconds?: number | null };
      pages: PageJson[];
    };
    return {
      totals: {
        pages: given.totals.pages,
        ciphertexts: given.totals.ciphertexts,
        streams: given.totals.streams ?? null,
        computeSeconds: given.totals.compute_seconds ?? null,
      },
      pages: given.pages.map((page) => ({
        id: page.id,
        state: page.state,
        ciphertexts: page.ciphertexts,
        size: page.size,
        replyCiphertexts: page.reply_ciphertexts,
        replySize: page.reply_size ?? null,
        computeSeconds: page.compute_seconds ?? null,
        streams: page.streams ?? null,
        createdAt: page.created_at,
        finishedAt: page.finished_at ?? null,
      })),
    };
  }

  toString(): string {
    return `BlindAPI(${this.baseUrl}, ${this.signedIn ? 'signed in' : 'not signed in'})`;
  }
}
