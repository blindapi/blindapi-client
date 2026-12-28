// Sessions, and what every model's namespace has.

import { KeyRetiredError, NotSetUpError, RefusedError } from './errors.js';
import { MODELS } from './device.js';
import type { Devices } from './native.js';

interface SessionJson {
  id: string;
  state: string;
  revision: number;
  reason?: string;
  estimate?: number | null;
  created_at: string;
  ready_at?: string | null;
  idle_ends_at?: string | null;
  ended_at?: string | null;
  release?: string | null;
  words: string;
  cold_start?: string | null;
  explains_wait?: boolean;
  slower?: boolean;
}

/** A session as the service last described it: a machine that is ready for this account's
 * requests, or on the way to it. */
export class Session {
  readonly id: string;
  /** `queued`, `starting`, `ready`, `ended` or `failed`. */
  readonly state: string;
  readonly revision: number;
  /** Why it is waiting, or why it is over, for a program: `capacity`, `idle`,
   * `ended_by_account`, `keys_replaced`, `keys_removed`, `keys_expired`, `access_removed`,
   * `account_limit` or `service`; empty where there is nothing to say. `describe()` has it
   * in words. */
  readonly reason: string;
  /** Seconds until it is ready, about, when the service can say. */
  readonly estimate?: number;
  readonly createdAt: string;
  readonly readyAt?: string;
  readonly idleEndsAt?: string;
  readonly endedAt?: string;
  /** The release whose model the session is with, such as `scribe-1`. */
  readonly release?: string;
  /** What the wait at the start of a session is, in plain words, while a machine is being
   * started for it; not there in any other state. `describe()` says it once for a session
   * that is followed with `session()`; this is for a caller that follows one itself. */
  readonly coldStart?: string;
  /** Whether this is the news with which `describe()` says what the wait is. */
  readonly explainsWait: boolean;
  /** Whether `estimate` is longer than one the service gave for this session before, which
   * `describe()` says in words. */
  readonly slower: boolean;
  readonly #words: string;
  readonly #json: string;

  /** @internal The library's own JSON for a session. */
  constructor(json: string) {
    const given = JSON.parse(json) as SessionJson;
    this.id = given.id;
    this.state = given.state;
    this.revision = given.revision;
    this.reason = given.reason ?? '';
    this.estimate = given.estimate ?? undefined;
    this.createdAt = given.created_at;
    this.readyAt = given.ready_at ?? undefined;
    this.idleEndsAt = given.idle_ends_at ?? undefined;
    this.endedAt = given.ended_at ?? undefined;
    this.release = given.release ?? undefined;
    this.coldStart = given.cold_start ?? undefined;
    this.explainsWait = given.explains_wait ?? false;
    this.slower = given.slower ?? false;
    this.#words = given.words;
    this.#json = json;
  }

  get isReady(): boolean {
    return this.state === 'ready';
  }

  /** Over, one way or the other; a new one may be asked for. */
  get isOver(): boolean {
    return this.state === 'ended' || this.state === 'failed';
  }

  /** One line on where the session is, for a person. On the first news of a session that
   * waits for a machine to start, what that wait is comes before it, on a line of its own. A
   * session that is ready also says when it ends and how to end it now: an open session
   * keeps a machine running. */
  describe(): string {
    const how = this.howToEnd;
    return how === undefined ? this.#words : `${this.#words}. ${how}`;
  }

  /** For a session that is ready, when it ends and how to end it now, as a sentence;
   * `undefined` in any other state. `describe()` ends with it. */
  get howToEnd(): string | undefined {
    if (!this.isReady) return undefined;
    const left = this.idleEndsAt === undefined ? NaN : (Date.parse(this.idleEndsAt) - Date.now()) / 60_000;
    const minutes = Math.max(1, Math.round(left));
    const after = !(left > 0) ? 'after some minutes' : minutes === 1 ? 'after about a minute' : `after about ${minutes} minutes`;
    return `The session ends ${after} without a request; end it at once with client.sessions.end() or client.close()`;
  }

  /** @internal The session as the library takes it back. */
  json(): string {
    return this.#json;
  }
}

/** The model whose device makes the account's own calls, which are no model's. */
const ACCOUNT = 'scribe';

/**
 * This device's session: a machine that is ready for its requests.
 *
 * A model's namespace opens one (`client.tacet.session()`), and its requests do so by
 * themselves; these are for looking at the open one and ending it when the work is done. Each
 * device has one at a time for each kind of model, and an account as many as the service allows
 * (`RefusedError` with `too_many_sessions` past that); one left alone ends after a few idle minutes.
 */
export class Sessions {
  readonly #devices: Devices;
  #opened?: Session;
  /** @internal Told of the session a request opened, and with `undefined` that there is none
   * any more: whoever ends a client's session with the program keeps what is left to end. */
  changed?: (opened: Session | undefined) => void;
  /** @internal The model whose request opened it: where a key change replaced the session on
   * the way, that model's device knows which one stands for it now. */
  openedBy = ACCOUNT;

  /** @internal */
  constructor(devices: Devices) {
    this.#devices = devices;
  }

  /** @internal The session a request of this client opened, until it is ended. */
  get opened(): Session | undefined {
    return this.#opened;
  }

  /** @internal */
  set opened(session: Session | undefined) {
    this.#opened = session;
    this.changed?.(session);
  }

  /** A call about the session through a model's device, on a lane of its own beside the
   * model's requests: each kind of model asks after the session on its own keys. */
  #through<T>(model: string, work: (device: Parameters<Parameters<Devices['run']>[1]>[0]) => Promise<T>): Promise<T> {
    return this.#devices.run(model, work, `session:${model}`);
  }

  /** This device's open session, if it has one. Starts nothing. Each kind of model has keys of
   * its own, so this asks first through the model whose request of this client opened one, then
   * through the others. */
  async current(): Promise<Session | undefined> {
    const first = this.openedBy;
    for (const model of [first, ...MODELS.filter((one) => one !== first)]) {
      const found = (await this.#through(model, (device) => device.currentSession())) as string | undefined;
      if (found === undefined) continue;
      return new Session(found);
    }
    return undefined;
  }

  // (Whose a session is, and which one stands for it after a key change, the library says, from the
  // notes in the device's store: so any model's device follows and ends any of its sessions.)

  /** Wait once for news of a session of this device's: it resolves when the session has
   * changed, or after the service's longest wait with the session as it was. One that has ended
   * comes back as over, with why. Another device's session is refused (`RefusedError`,
   * `keys_not_ours`); an answer about another session than the one asked after throws
   * `ProtocolError`, and no session comes back. Where this device's key was renewed since, the
   * session that took its place does. */
  async follow(session: Session): Promise<Session> {
    return new Session((await this.#through(ACCOUNT, (device) => device.follow(session.json()))) as string);
  }

  /** End a session of this device's (its open one, if none is given). Another device's is
   * refused (`RefusedError`, `keys_not_ours`) and nothing is asked of the service; for one that
   * is over already nothing is asked either. */
  async end(session?: Session): Promise<void> {
    const ending = session ?? (await this.current());
    if (ending) {
      await this.#through(ACCOUNT, (device) => device.end(ending.json()));
    }
    // (Another one this client opened, for another kind of model, is still its to end.)
    if (session === undefined || this.#opened?.id === session.id) this.opened = undefined;
  }

  /** @internal End the session this client opened, if it is still this device's open one,
   * through the device of the model that opened it. */
  async endWhatWasOpened(): Promise<void> {
    const opened = this.opened;
    if (!opened) return;
    // (Forgotten only once it is over: one whose end failed can be ended again.)
    const current = await this.current();
    if (current && current.id === (await this.#devices.run(this.openedBy, async (device) => device.sessionNow(opened.json())))) await this.end(current);
    if (this.opened === opened) this.opened = undefined;
  }

  /** @internal The same as the program ends, when nobody is left to hear an error: with `last`
   * (no more tries after this one), what went wrong is a line for whoever logs, since the
   * session then keeps its machine. Whether it went right. */
  async endWithProgram(last = true): Promise<boolean> {
    try {
      await this.endWhatWasOpened();
      return true;
    } catch (failure) {
      if (last) this.#devices.log.say('warn', 'blindapi.session', `the session was not ended with the program (${(failure as Error).message}): one left alone ends after a few idle minutes`);
      return false;
    }
  }
}

/** What a model's namespace is made with: the devices, and what the client was told to do
 * with the news a request causes by itself. */
export interface Surroundings {
  devices: Devices;
  /** Set a device up for a model at its first request, if it never was. */
  firstRun(model: string): Promise<void>;
  /** After a session was refused with this code: whether to ask for it once more, once the
   * device has done what there was to do (keys the service no longer has are sent anew). */
  mended(model: string, code: string): Promise<boolean>;
  /** Hears of every change of a session a request opens for itself. */
  onSession?: (session: Session) => void;
  /** Told of a session a request opened, which the client ends when it is closed. */
  opened(session: Session, model: string): Promise<void>;
  /** Told of every request of a model's that was answered. */
  answered(model: string): Promise<void>;
}

/** What every model's namespace has: sessions with the model, and the release in use. */
export class Model {
  /** The model's name without its number, as the service's calls name it. */
  readonly model: string;
  /** @internal */
  protected readonly around: Surroundings;

  /** @internal */
  constructor(model: string, around: Surroundings) {
    this.model = model;
    this.around = around;
  }

  /** @internal One call of this model's device, after the calls made of it before. */
  protected device<T>(work: Parameters<Devices['run']>[1]): Promise<T> {
    return this.around.devices.run(this.model, work) as Promise<T>;
  }

  /** @internal A call of the caller's, whose work is shown while it runs. */
  protected during<T>(work: () => Promise<T>): Promise<T> {
    return this.around.devices.during(work);
  }

  /** @internal One request of this model's: when it was answered, the device looks after its
   * keys (`Device.answered`). */
  protected async request<T>(work: Parameters<Devices['run']>[1]): Promise<T> {
    const answer = await this.device<T>(work);
    await this.around.answered(this.model);
    return answer;
  }

  /**
   * @internal The session for a request whose caller gave none, once `check` has passed
   * (`looked`). A session may start a machine, so what the device can refuse by itself is
   * refused before one is asked for.
   */
  protected async checked(check: Parameters<Devices['run']>[1], hopeless?: () => Promise<boolean>): Promise<Session> {
    await this.looked(check, hopeless);
    return this.session();
  }

  /** @internal The session for a call by hand whose caller gave none, once `check` has passed.
   * A device that is not set up has sent nothing before, so it is not set up for this. */
  protected again(check: Parameters<Devices['run']>[1]): Promise<Session> {
    return this.checked(check, async () => true);
  }

  /**
   * @internal What `look` gives: the library's own look at what the caller gave, with
   * nothing sent. On a device that is not set up for this model yet it is set up first,
   * unless `hopeless` says that the look is known to fail then too, so that no keys are made
   * and sent for it; on one that is, the look comes before a key is renewed.
   */
  protected async looked<T>(look: Parameters<Devices['run']>[1], hopeless: () => Promise<boolean> = async () => false): Promise<T> {
    try {
      await this.release();
    } catch (failure) {
      if (!(failure instanceof NotSetUpError)) throw failure;
      if (!(failure instanceof KeyRetiredError) && !(await hopeless())) await this.around.firstRun(this.model);
    }
    return this.device<T>(look);
  }

  /** The release of the model this device is set up for, such as `scribe-1`. */
  release(): Promise<string> {
    return this.device((device) => device.release());
  }

  /**
   * A session with this model: a new one, or this device's open one.
   *
   * With `wait` (the default) this resolves when requests can be sent, which can take a
   * while the first time; `onUpdate` hears of every change on the way (without it the
   * client's `onSession` does; the same lines are in the log either way), and
   * `session.describe()` words one for a person: the first line of a session that waits for
   * a machine to start says what that wait is. A session that fails on the way throws `ServerError`; asking again is allowed (after a while,
   * where it is a `CapacityError`: the service had no machine for it). A device has one
   * session at a time for each kind of model: while one with another model of the same kind is
   * open this throws `RefusedError` with the code `session_open`, and that one is to be ended first. An account has as many as the
   * service allows: past that this throws `RefusedError` with `too_many_sessions`, until
   * another device's session has ended.
   *
   * Nothing has to be set up first: on a device that was never set up for this model this
   * runs the set-up itself (the client's `onSetUp` hears its progress), which the first time
   * means making this device's keys and sending them. Where the service no longer has the keys
   * it had (they were deleted, or were kept their time), new ones are made and sent, which is
   * told in the same way, the reason first; a device does that a few times a month at most.
   */
  session(options: { onUpdate?: (session: Session) => void; wait?: boolean } = {}): Promise<Session> {
    return this.during(() => this.#session(options));
  }

  async #session(options: { onUpdate?: (session: Session) => void; wait?: boolean }): Promise<Session> {
    await this.around.firstRun(this.model);
    const tell = options.onUpdate ?? this.around.onSession;
    const hear = tell && this.around.devices.settled((json: string) => tell(new Session(json)));
    const ask = () => this.device<string>((device) => (options.wait === false ? device.openSession() : device.session(hear)));
    let given: string;
    try {
      given = await ask();
    } catch (failure) {
      // The service has moved this kind of model on, or no longer has this device's keys. What
      // there is to do about it, and how often, is the library's to say; a second refusal is
      // the caller's.
      if (!(failure instanceof RefusedError) || !(await this.around.mended(this.model, failure.code))) throw failure;
      given = await ask();
    }
    const session = new Session(given);
    // The client ends a session it opened when it is closed.
    await this.around.opened(session, this.model);
    return session;
  }
}
