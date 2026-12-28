// This device: the first run and the keys on their way to the service. Both are the Rust
// library's own calls (`set_up` and `send_rest` of its core); what is written here is which
// models they are made for, and the rest of the keys going up beside the device's work.

import { BlindAPIError, KeyRetiredError, NotFoundError, NotSetUpError, NotSignedInError, UnusableError } from './errors.js';
import type { Devices, Shown } from './native.js';

/** The models this library has, by the names the service's calls give them. The fast one of a
 * job is a model of its own name, beside the accurate one in its namespace. */
export const MODELS = ['scribe', 'tacet', 'tacet-fast', 'heron', 'heron-fast', 'cascade', 'cascade-fast', 'amber'];

/** One thing the first run did or is doing, with the library's own sentence for it. An
 * upload is told of every tenth of the way, not at every part. */
export type SetupProgress = Stage & {
  /** The library's sentence for this stage, as the command-line program and the log say it. */
  line: string;
};

type Stage =
  /** The release in service, by name. */
  | { stage: 'release'; name: string }
  /** One of the release's files is being fetched: its size in bytes. */
  | { stage: 'fetching'; name: string; total: number }
  /** A new secret key was made and kept. It never leaves this device. */
  | { stage: 'secret_made' }
  /** Only on a service from before several devices: the account already has keys, under this id,
   * and the ones about to be sent take their place. A current service keeps each device's keys
   * beside the others' and replaces nothing. */
  | { stage: 'replaces'; name: string }
  /** Keys made so far, of how many. */
  | { stage: 'making_keys'; done: number; total: number }
  /** Bytes of the keys sent so far, of how many. */
  | { stage: 'uploading'; done: number; total: number }
  /** The service holds this device's keys. Where it takes them in two uploads, this comes
   * after the smaller first one. */
  | { stage: 'ready' }
  /** The keys go in one upload although the service offered two; `name` says why. */
  | { stage: 'at_once'; name: string }
  /** Bytes of the rest of the keys sent so far, of how many. */
  | { stage: 'rest'; done: number; total: number }
  /** The service holds every key: the first part and the rest. */
  | { stage: 'whole' }
  /** The next key on its way, when the one in use has been used for most of the requests a
   * key is used for: why, the upload (`done` of `total` bytes), and that the device is on
   * it. It happens beside the device's work and needs nothing. */
  | { stage: 'renewal'; done?: number; total?: number }
  /** The device's secret key was retired and is used for nothing more; `name` says why (the
   * service no longer has the keys made from it, for one). A
   * new key is made and its keys sent, which is what follows. */
  | { stage: 'key_retired'; name: string };

/**
 * How sending the rest of the device's keys came out: `arrived`; `not_needed` (the keys
 * went in one upload); `gone` (the account's keys are no longer this device's, and nothing
 * more is sent); `refused` (the service could not use the rest twice, or three tries never got
 * there, and the device tries no more by itself; `sendRest({ again: true })` is for a person to
 * try once more); `taken` (the keys have a rest for
 * another model's parameters, named in `detail`).
 */
export interface RestResult {
  outcome: 'arrived' | 'not_needed' | 'gone' | 'refused' | 'taken';
  detail?: string;
}

/** One thing in the line of the rest's lanes: whether it is the one in them now, and whether
 * a caller waits for it. */
interface Turn {
  running: boolean;
  waitedFor: boolean;
}

/** The rest's upload as `device.rest` settles: a `RestResult`, or `failed` with what stopped it. */
export type RestSettled = RestResult | { outcome: 'failed'; error: unknown };

/** What the service holds of this device's keys. */
export interface KeysHeld {
  bundle: string;
  /** Whether they are this device's own. If not, they are the account's one set of keys, from
   * another device or an older version, and this one needs `device.setUp()` again; where the
   * account holds only other devices' keys there is nothing to show (`keys()` gives
   * `undefined`). */
  mine: boolean;
  /** Whether they are every key the model asks for, or the first part only. Requests work
   * either way. */
  whole: boolean;
  /** `uploading`, `ready` or `refused`; `null` when no rest was sent. */
  restState: string | null;
  restSent: number;
  restSize: number;
}

/** One line on a stage of the first run, for a person: the library's own sentence for it
 * (`progress.line`), which says that a set-up happens once and what it is waiting for. */
export function describeProgress(progress: SetupProgress): string {
  return progress.line;
}

const REST_ORDER = ['gone', 'refused', 'taken', 'arrived', 'not_needed'];

/** A stage as the library tells it, `(stage, name, done, total, line)`, as a `SetupProgress`. */
function told(tell: (progress: SetupProgress) => void) {
  return (stage: string, name: string | undefined, done: number | undefined, total: number | undefined, line: string) => {
    // Only what the stage has: a stage with no name has no `name` at all.
    const given = Object.fromEntries(Object.entries({ stage, name, done, total, line }).filter(([, value]) => value !== undefined));
    tell(given as unknown as SetupProgress);
  };
}

/** The rest of the keys for a caller who did not ask to watch it: told of once when it
 * starts and once when the service holds every key, so that nothing keeps arriving once the
 * answer is there. What is between is in the log at `debug`. */
function quietly(tell: (progress: SetupProgress) => void): (progress: SetupProgress) => void {
  return (progress) => {
    // The first line of an upload says that it has started and needs nothing.
    if ((progress.stage !== 'rest' && progress.stage !== 'renewal') || !progress.done) tell(progress);
  };
}

/**
 * This device: the secret key it keeps, and the keys the service holds for it.
 *
 * The secret key is made here, kept in the client's store and never leaves it. The service
 * gets evaluation keys, which let it compute on what this device encrypts and decrypt none
 * of it. A device has a secret key for each kind of work (filling in forms, finding things
 * in a text, sorting texts); models that do the same kind of work share it.
 */
export class Device {
  readonly #devices: Devices;
  readonly #onSetUp?: (progress: SetupProgress) => void;
  #setUpFor: string[] = [];
  #firstRuns: Promise<unknown> = Promise.resolve();
  /** Whether something goes up beside the device's work now. */
  #busy = false;
  /** When a renewal was last started here, so that one the service does not take is not
   * tried again after every request. */
  #renewalTried = 0;
  /** The models the service was found to have moved on, whose next key is to be made. */
  readonly #movedOn = new Set<string>();
  /** The models whose unfinished second upload was looked for in this program. */
  readonly #lookedForRest = new Set<string>();
  /**
   * The rest of the keys on its way, once `setUp` or `sendRest` started it. It never
   * rejects: it settles with how the upload came out, or with `failed` and what stopped it.
   * A Node program that has nothing else left to do ends its session; where it asked to see
   * its progress it stays until the upload is through (Ctrl-C ends that wait at once), and
   * elsewhere it doesn't, unless it waits for this. Stopped before it is through (or a page
   * that is closed), whatever has arrived stays, and the next `setUp` carries on.
   */
  get rest(): Promise<RestSettled> | undefined {
    // The program may wait for it now, and so for everything in line before it.
    const at = this.#restTurn ? this.#turns.indexOf(this.#restTurn) : -1;
    for (const turn of this.#turns.slice(0, at + 1)) turn.waitedFor = true;
    return this.#rest;
  }

  #rest?: Promise<RestSettled>;
  #restTurn?: Turn;
  /** What goes on in the lanes of the rest of the keys and of renewals (`rest:`), one at a time
   * in the order it was asked for: what is not over yet, and the end of the line. */
  readonly #turns: Turn[] = [];
  #line: Promise<unknown> = Promise.resolve();

  readonly #beside?: (upload: Promise<unknown>, awaited: () => boolean, stop: () => void) => void;

  /** @internal `beside` is told of every upload that goes on beside the device's work unasked
   * for once it has begun, of whether the program may be waiting for it, and of what stops it
   * (and nothing else). */
  constructor(devices: Devices, onSetUp?: (progress: SetupProgress) => void, beside?: (upload: Promise<unknown>, awaited: () => boolean, stop: () => void) => void) {
    this.#devices = devices;
    this.#onSetUp = onSetUp;
    this.#beside = beside;
  }

  /**
   * Everything the device needs before its first request, and nothing if it is all there.
   *
   * It makes a secret key if the device has none, makes and sends the device's keys if the
   * service does not hold them, and fetches and checks what each model needs on the device.
   * Safe to call at every start: an upload that was cut short carries on with the parts
   * still missing. `onProgress` hears of each stage.
   *
   * Calling this is not needed before a first request: a model's first request on a device
   * that was never set up for it runs the set-up for that model by itself (the client's
   * `onSetUp` hears its progress). It is here for setting a device up ahead of time, and for
   * renewing a key that was retired.
   *
   * `models` names the models to set up (`['tacet']`). Models that do the same kind of work
   * share the device's keys, so a second one of a kind costs no new keys; one that does
   * another kind of work has keys of its own, made and sent for it. Without `models` the
   * ones this device was set up for before are looked after, and a device that has none yet
   * throws `UnusableError`: nothing is made or sent for a model nobody named.
   *
   * The service says which encryption parameters a model is on; it does not get to choose
   * them. Parameters this version of the library does not carry are refused before anything
   * is fetched or a key made (a `ReleaseError`).
   *
   * Where the service takes a device's keys in two uploads, this resolves after the smaller
   * first one: the device is ready, and the rest goes up by itself while it works
   * (`device.rest`; `onProgress` hears of it as `rest` and `whole`). `rest: 'wait'` resolves
   * only when the rest has arrived too, and `rest: 'later'` leaves it for `sendRest`: it is
   * put off, in every program or page that uses this store, until that is called.
   */
  async setUp(
    options: {
      onProgress?: (progress: SetupProgress) => void;
      models?: string[];
      rest?: 'background' | 'wait' | 'later';
    } = {},
  ): Promise<void> {
    await this.#devices.during(() => this.#setUp(options, true));
  }

  /** The models this device was set up for. */
  async #has(): Promise<string[]> {
    const has: string[] = [];
    for (const model of MODELS) {
      try {
        await this.#devices.run(model, (device) => device.release());
      } catch (failure) {
        if (!(failure instanceof NotSetUpError)) throw failure;
        if (!(failure instanceof KeyRetiredError)) continue;
      }
      has.push(model);
    }
    return has;
  }

  /** `setUp`; without `watchRest` the rest of the keys is told of twice (`quietly`). */
  async #setUp(
    options: { onProgress?: (progress: SetupProgress) => void; models?: string[]; rest?: 'background' | 'wait' | 'later' },
    watchRest: boolean,
  ): Promise<void> {
    const devices = this.#devices;
    // Before anything is asked, made or kept: keys are for an account.
    if ((await devices.account()) === undefined) throw new NotSignedInError('not signed in');
    for (const model of options.models ?? []) {
      if (!MODELS.includes(model)) throw new UnusableError(`this version of the library knows no model called ${model}`);
    }
    // Keys are large and each kind of work has its own, so none are made for a model nobody
    // named: without names, it is the models this device has that are looked after.
    const wanted = options.models?.length ? options.models : await this.#has();
    if (!wanted.length) {
      throw new UnusableError("this device is not set up for any model yet: name the ones to set it up for, such as device.setUp({ models: ['tacet'] })");
    }
    const tell = options.onProgress && this.#told(options.onProgress);
    for (const model of wanted) await devices.run(model, (device) => device.setUp(tell, false));
    this.#setUpFor = [...new Set([...this.#setUpFor, ...wanted])];
    if (options.rest === 'later') {
      for (const model of wanted) await devices.run(model, (device) => device.putRestOff());
      return;
    }
    const watched = options.onProgress && !watchRest ? quietly(options.onProgress) : options.onProgress;
    const upload = this.#inBackground(watched, false, undefined, false, options.rest === 'wait' ? 'running' : 'beside');
    if (options.rest === 'wait') {
      const settled = await upload;
      if (settled.outcome === 'failed') throw settled.error;
    }
  }

  /**
   * What a model's first request does on a device that was never set up for it: the set-up,
   * for that model alone, with the client's `onSetUp` hearing its progress. Nothing when the
   * device is set up. A key that was retired is renewed here, before a session is asked for,
   * so that no machine is started with keys that are used for nothing more.
   *
   * @internal
   */
  firstRun(model: string): Promise<void> {
    return this.#inTurn(async () => {
      const devices = this.#devices;
      try {
        await devices.run(model, (device) => device.release());
        return;
      } catch (failure) {
        if (failure instanceof KeyRetiredError) {
          const tell = this.#onSetUp && this.#told(this.#onSetUp);
          await this.#inLine(() => this.#renewing(model, tell, true, 'running'), true).done;
          void this.#inBackground(this.#onSetUp && quietly(this.#onSetUp), false, model);
          return;
        }
        if (!(failure instanceof NotSetUpError)) throw failure;
      }
      if ((await devices.account()) === undefined) throw new NotSignedInError('not signed in: sign in before the first request');
      if (!(await devices.run(model, (device) => device.inService()))) {
        throw new NotFoundError(`the service does not have the model ${model} in service`);
      }
      // The request's answer comes first; the rest of the keys is told of twice. Each stage
      // is in the log, in the library's own words.
      await this.#setUp({ onProgress: this.#onSetUp, models: [model] }, false);
    });
  }

  /**
   * What a refused session asks of the device, and whether to ask for the session once more:
   * keys the service no longer has, or has none of for the release it is on now, are made and
   * sent, and `onSetUp` hears why before it begins. All of it is the library's: when, of which
   * key, and how often a device does it by itself.
   *
   * @internal
   */
  mended(model: string, code: string): Promise<boolean> {
    return this.#inTurn(async () => {
      const tell = this.#onSetUp && this.#told(this.#onSetUp);
      const mend = await this.#devices.run(model, async (device) => {
        const mend = (await device.mend(code)) as 'not' | 'ask_again' | 'send_keys';
        if (mend === 'send_keys') await device.setUp(tell, true);
        return mend;
      });
      if (mend === 'send_keys') {
        this.#setUpFor = [...new Set([...this.#setUpFor, model])];
        void this.#inBackground(this.#onSetUp && quietly(this.#onSetUp), false, model);
      }
      return mend !== 'not';
    });
  }

  /** One at a time: two first requests set a device up once, and two that were refused for the
   * same reason send its keys once. */
  #inTurn<T>(run: () => Promise<T>): Promise<T> {
    const done = this.#firstRuns.then(run, run);
    this.#firstRuns = done.catch(() => undefined);
    return done;
  }

  /** One renewal, on a device object of its own, so that the model's requests do not wait. */
  #renewing(model: string, tell: ReturnType<typeof told> | undefined, atOnce: boolean, shown: Shown): Promise<boolean> {
    return this.#devices.run(model, (device) => device.renew(tell, atOnce) as Promise<boolean>, `rest:${model}`, shown);
  }

  /**
   * After every request that was answered: if the key it went under has been used for most of
   * its budget, the next one is made and its keys sent while the device works (`rest`), so
   * that no request has to wait for that when the key runs out. When that is, is the
   * library's to say, from the device's own count.
   *
   * @internal
   */
  async answered(model: string): Promise<void> {
    if (this.#busy || (await this.#carryOn(model)) || Date.now() - this.#renewalTried < 600_000) return;
    let due: string | undefined;
    try {
      due = await this.#devices.run(model, (device) => device.renewalDue() as Promise<string | undefined>);
    } catch {
      // The request was answered and its answer is not lost to a look at the key: what is
      // wrong in the store is the next request's to say.
      return;
    }
    if (due === undefined && !this.#movedOn.delete(model)) return;
    this.#renewalTried = Date.now();
    void this.#inBackground(this.#onSetUp && quietly(this.#onSetUp), false, model, true);
  }

  /** Once a program, after its first answer: a second upload that an earlier program began,
   * or left undone, is taken up again, unless somebody put it off. Whether one was. */
  async #carryOn(model: string): Promise<boolean> {
    if (this.#lookedForRest.has(model)) return false;
    this.#lookedForRest.add(model);
    try {
      if (!(await this.#devices.run(model, (device) => device.restWaiting() as Promise<boolean>))) return false;
    } catch {
      // As for a look at the key: the answer is not lost to it.
      return false;
    }
    void this.#inBackground(this.#onSetUp && quietly(this.#onSetUp), false, model);
    return true;
  }

  /**
   * At every new session: whether the service has moved the model on to a release this
   * device's key is not for. The next one is then made after the request (`answered`), while
   * the service still takes the key in use.
   *
   * @internal
   */
  async lookAhead(model: string): Promise<void> {
    try {
      if ((await this.#devices.run(model, (device) => device.movedOn() as Promise<string | undefined>)) !== undefined) this.#movedOn.add(model);
    } catch (failure) {
      // The session is there and works; what the service says of its next release is for
      // later, and is asked again at the next session.
      if (!(failure instanceof BlindAPIError)) throw failure;
      this.#devices.log.say('warn', 'blindapi.setup', failure.message);
    }
  }

  /** Why this device's key for `model` (the first model set up, if none is named) is due for
   * renewal, in a sentence, or `undefined` while it is not. Asks the service nothing. */
  renewalDue(model?: string): Promise<string | undefined> {
    return this.#devices.run(this.#of(model), (device) => device.renewalDue() as Promise<string | undefined>);
  }

  /**
   * Renew this device's key for `model` now, if it is due, and wait for it: whether the
   * device is on a new key.
   *
   * Not needed: a key is used for a limited number of requests, and the client renews it by
   * itself, in the background, well before they run out. This is for doing it at a time of
   * your own. The key in use goes on working until the next one's keys are there. `atOnce`
   * does not wait for the service to have them prepared.
   */
  async renew(options: { onProgress?: (progress: SetupProgress) => void; model?: string; atOnce?: boolean } = {}): Promise<boolean> {
    const model = this.#of(options.model);
    const tell = options.onProgress && this.#told(options.onProgress);
    // In line after what goes up already, and waited for, with all of that, by the caller.
    const renewed = await this.#inLine(() => this.#devices.during(() => this.#renewing(model, tell, options.atOnce ?? false, 'running')), true).done;
    if (renewed) void this.#inBackground(options.onProgress && quietly(options.onProgress), false, model);
    return renewed;
  }

  /** A caller's callback as the library tells it, which may write something. */
  #told(tell: (progress: SetupProgress) => void): ReturnType<typeof told> {
    return this.#devices.settled(told(tell));
  }

  #of(model: string | undefined): string {
    const of = model ?? this.#setUpFor[0] ?? MODELS[0]!;
    if (!MODELS.includes(of)) throw new UnusableError(`this version of the library knows no model called ${of}`);
    return of;
  }

  /** What goes up beside the device's work, as a promise that never rejects, kept as `rest`:
   * the rest of the keys, for `only` one model or for every one set up here, and first, with
   * `renew`, that model's next key. `shown` is `running` where a caller waits for it. */
  #inBackground(onProgress: ((progress: SetupProgress) => void) | undefined, again: boolean, only?: string, renew = false, shown: Shown = 'beside'): Promise<RestSettled> {
    // One at a time: a second upload of the same rest would only abandon the first. One a
    // caller waits for is the caller's: the program goes on when it is through.
    const { done, turn } = this.#inLine(async (turn): Promise<RestSettled> => {
      this.#busy = true;
      // What nobody asked for is told of once it is under way, with what stops it, and that
      // only while it is the one in the lanes.
      if (shown === 'beside') this.#beside?.(done, () => turn.waitedFor, () => turn.running && this.#devices.stop('rest:'));
      try {
        if (only !== undefined && renew) await this.#renewing(only, onProgress && this.#told(onProgress), false, shown);
        return await this.#restOfAll(onProgress, again, shown, only);
      } catch (error) {
        return { outcome: 'failed', error };
      } finally {
        this.#busy = false;
      }
    }, shown === 'running');
    this.#rest = done;
    this.#restTurn = turn;
    return done;
  }

  /** `work` in its turn in the lanes of the rest and of renewals. `waited`: a caller waits for
   * it, and so for everything in line before it. */
  #inLine<T>(work: (turn: Turn) => Promise<T>, waited: boolean): { done: Promise<T>; turn: Turn } {
    const turn: Turn = { running: false, waitedFor: waited };
    if (waited) for (const before of this.#turns) before.waitedFor = true;
    this.#turns.push(turn);
    const done = this.#line.then(async () => {
      turn.running = true;
      try {
        return await work(turn);
      } finally {
        turn.running = false;
        this.#turns.splice(this.#turns.indexOf(turn), 1);
      }
    });
    this.#line = done.catch(() => undefined);
    return { done, turn };
  }

  async #restOfAll(onProgress: ((progress: SetupProgress) => void) | undefined, again: boolean, shown: Shown, only?: string): Promise<RestResult> {
    const results: RestResult[] = [];
    // The models this client set up; in a program that set none up, the ones set up before.
    const named = only !== undefined || this.#setUpFor.length > 0;
    const sent = new Set<string>();
    const tell = onProgress && this.#told(onProgress);
    let notSetUp: unknown;
    for (const model of only !== undefined ? [only] : named ? this.#setUpFor : MODELS) {
      try {
        // On a device of its own for the model, so that the model's requests do not wait.
        // Models that do the same kind of work share a key, and so its rest: once a kind.
        const outcomeOf = await this.#devices.run(
          model,
          async (device) => {
            if (sent.has(device.keyClass)) return undefined;
            const found = (await device.sendRest(tell, again)) as [RestResult['outcome'], string | undefined];
            sent.add(device.keyClass);
            return found;
          },
          `rest:${model}`,
          shown,
        );
        if (!outcomeOf) continue;
        const [outcome, detail] = outcomeOf;
        results.push(detail === undefined ? { outcome } : { outcome, detail });
      } catch (failure) {
        if (named || !(failure instanceof NotSetUpError)) throw failure;
        notSetUp ??= failure;
      }
    }
    if (!results.length && notSetUp) throw notSetUp;
    results.sort((a, b) => REST_ORDER.indexOf(a.outcome) - REST_ORDER.indexOf(b.outcome));
    return results[0] ?? { outcome: 'not_needed' };
  }

  /**
   * Send the rest of the device's keys, where the service takes them in two uploads.
   *
   * `setUp` does this by itself; this is for a device set up with `rest: 'later'`, for
   * carrying on after a connection was lost, and with `again` for trying once more after
   * the device has given up by itself (`refused`). What has arrived is never sent again. It
   * rejects with what stopped it.
   */
  async sendRest(options: { onProgress?: (progress: SetupProgress) => void; again?: boolean } = {}): Promise<RestResult> {
    const settled = await this.#devices.during(() => this.#inBackground(options.onProgress, options.again ?? false, undefined, false, 'running'));
    if (settled.outcome === 'failed') throw settled.error;
    return settled;
  }

  /** What the service holds of this device's keys for `model` (`'tacet'`), or `undefined`
   * when it holds none. Models that do different kinds of work have keys of their own;
   * without `model` this is the first model set up in this program. */
  async keys(model?: string): Promise<KeysHeld | undefined> {
    const of = this.#of(model);
    const held = (await this.#devices.run(of, (device) => device.keysHeld())) as string | undefined;
    if (held === undefined) return undefined;
    const given = JSON.parse(held) as { bundle: string; mine: boolean; whole: boolean; rest_state: string | null; rest_sent: number; rest_size: number };
    return { bundle: given.bundle, mine: given.mine, whole: given.whole, restState: given.rest_state, restSent: given.rest_sent, restSize: given.rest_size };
  }
}
