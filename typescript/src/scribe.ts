// Scribe: fills in the forms of a web page with values from a vault on this device.
//
// A task is one thing the user asked for ("Sign in to my Acme account."). It runs as a loop
// of steps on a page: the page is read and encrypted here, the service computes on it
// without seeing it, the reply is opened here, and what it proposes is checked on this
// device before any of it reaches the caller. `ScribeTask.run` is that loop on a browser;
// `step` is one turn of it for a caller that drives the browser itself.

import type * as Module from '../wasm/blindapi_wasm.js';
import { RefusedError, UnusableError, module } from './errors.js';
import { Model } from './sessions.js';
import type { Wasm } from './native.js';
import type { Session, Surroundings } from './sessions.js';

/** The browser could not do something. Where it is a call, the model is told at the next step and
 * the task goes on.
 *
 * The Playwright adapter and `ScribeTask.run` throw it with a sentence of this library's for the
 * kind of trouble, and with nothing of the browser driver's own error: that may repeat what was
 * typed. */
export class BrowserError extends Error {
  override name = 'BrowserError';
}

/** The hold on the browser's requests (`Browser.guard`) could not be put on, or not be kept on,
 * and the task is over before anything more is typed. It is no `BrowserError` on purpose: a loop
 * that tells the model of those and goes on does not go on after this. */
export class NotGuardedError extends Error {
  override name = 'NotGuardedError';
}

/** @internal A browser driver's error as one that may be shown: which kind of trouble it was, in
 * the library's words, as a `kind` unless it was one of ours before. Nothing of the driver's is
 * kept, neither its text nor the error itself. */
export function browserError(wasm: Wasm, failure: unknown, kind: typeof BrowserError | typeof NotGuardedError = BrowserError): Error {
  const [name, message] = failure instanceof Error ? [failure.name, failure.message] : ['', String(failure)];
  const ours = [NotGuardedError, BrowserError].find((ours) => failure instanceof ours);
  return new (failure instanceof NotGuardedError ? NotGuardedError : kind)(wasm.trouble(ours ? message : `${name}: ${message}`));
}

/** What a run says when it cannot read the page it is to begin with. */
const UNREADABLE = "The browser page is closed or can't be read. Open a page and run again. No machine was started.";

/** What a task needs of a browser. `blindapi/playwright` has one for a Playwright page; any
 * other driver is these three methods. */
export interface Browser {
  /** The page as text: its address and its accessibility tree with a reference on every
   * element (the text of Playwright MCP's `browser_snapshot`). */
  snapshot(): Promise<string>;
  /**
   * Run `script` (a function of one element, as JavaScript source) on the element `target`
   * refers to. Resolves to `Looked`: its result as JSON text, and where the element is, as the
   * browser's driver knows it. A text alone is a look without the second, and no login and no
   * card is used then; `undefined` is an element that cannot be reached.
   */
  probe(target: string, script: string): Promise<string | Looked | undefined>;
  /** Carry out one call (a tool of Playwright MCP by name, with its arguments), on the very
   * element that `probe` was last asked about for its target, and on none that came in its place.
   * A text is written into that element and never typed through the page's keyboard, which goes
   * to whatever has the focus.
   * Throws `BrowserError` when the browser could not. */
  call(tool: string, args: Record<string, unknown>): Promise<void>;
  /**
   * Stop the page's requests that would take something typed to a place it may not go, for as
   * long as the task runs: a second hold on that, after the look at the button, and one that
   * goes by the request itself whatever the page's markup said.
   *
   * `refused` is asked of every request that takes the page, or a frame or a window of it,
   * somewhere, and gives the reason it may not go, or `undefined`. Resolves to what takes the
   * hold off again. A browser that cannot stop a request leaves this out. Where the hold cannot
   * be put on, or a later `call` finds that it cannot be kept, that throws `NotGuardedError`.
   */
  guard?(refused: LeaveRefused): Promise<() => Promise<void>>;
}

/** A request of the browser's that goes somewhere: its address, and what it sends if anything. */
export interface Leaving {
  url: string;
  contentType?: string;
  body?: Uint8Array;
}

/** Why a request may not go, or `undefined` if it may. */
export type LeaveRefused = (request: Leaving) => string | undefined;

/** What a look at one control gives. */
export interface Looked {
  /** What the script said, as JSON text. It runs in the page, which can answer in its place. */
  answer: string;
  /**
   * Where the element is: the address of the document it is in, then of the frame around that,
   * and so on, with the page's own address last. They are the browser driver's to say, by a
   * handle on that very element, and never taken from what a page says or from `answer`. A
   * frame's document that its parent is kept from is `'null'`, whatever its address.
   */
  frames: string[];
}

/** Looks at one control of the page: given the browser's reference for it and the probe (a
 * function of one element, as JavaScript source), runs the probe on that element and gives what
 * `Browser.probe` does, which is one. */
export type Look = (target: string, script: string) => Promise<string | Looked | undefined>;

/**
 * The values a task may type, and the sites each saved login belongs to.
 *
 * `values` maps keys such as `email`, `name.given` or `login.acme.password` to their values,
 * in the order given. `sites` says which domains a saved login is for: `{ acme:
 * ['acme.example'] }` lets `login.acme.*` be used on `acme.example` and hosts under it, and
 * nowhere else.
 *
 * Its values show in no log.
 */
export class Vault {
  readonly #values: [string, string][];
  readonly #sites: Record<string, string[]>;

  constructor(values: Record<string, string> | [string, string][], options: { sites?: Record<string, string[]> } = {}) {
    this.#values = (Array.isArray(values) ? values : Object.entries(values)).map(([key, value]) => [key, value]);
    this.#sites = Object.fromEntries(Object.entries(options.sites ?? {}).map(([site, domains]) => [site, [...domains]]));
  }

  keys(): string[] {
    return this.#values.map(([key]) => key);
  }

  get size(): number {
    return this.#values.length;
  }

  /** @internal The vault as the WebAssembly module reads it. */
  json(): string {
    return JSON.stringify({ values: this.#values, sites: this.#sites });
  }

  toString(): string {
    return `Vault(${this.size} entries)`;
  }

  toJSON(): { entries: number } {
    return { entries: this.size };
  }

  [Symbol.for('nodejs.util.inspect.custom')](): string {
    return this.toString();
  }
}

/** One call to make in the browser. It has passed the device's checks; its arguments hold
 * the vault's own values, so they show in no log. */
export class Call {
  /** The proposal the call carries out, with the vault's keys in place of its values. */
  readonly action: string;
  readonly tool: string;
  /** Whether it is a press that sends a form. Just before making it, ask
   * `ScribeTask.pressRefused`: the page may have changed since the step. */
  readonly lookAgain: boolean;
  readonly #arguments: Record<string, unknown>;

  /** @internal */
  constructor(action: string, tool: string, args: Record<string, unknown>, lookAgain = false) {
    this.action = action;
    this.tool = tool;
    this.lookAgain = lookAgain;
    this.#arguments = args;
  }

  get arguments(): Record<string, unknown> {
    return this.#arguments;
  }
}

/** Something the model proposed and the device's checks refused, with the reason. It is for
 * the user's eyes: nothing of it is sent anywhere. */
export interface HeldBack {
  action: string;
  why: string;
}

/** Make these calls in the browser, in order, then step again on the new page. */
export interface Act {
  kind: 'act';
  calls: Call[];
  heldBack: HeldBack[];
}

/**
 * The task is over, and nothing more is sent for it.
 *
 * `reason` is `done` (the model says the task is complete), `gave_up` (it says it cannot do the
 * task), `not_sent` (the form was not to be sent, by `submit: false` or by the task: it is filled as
 * far as Scribe could, and no button was pressed), `stuck`
 * (nothing can be carried out that would change the page; `heldBack` says what was refused),
 * `step_limit` (the task has sent as many pages as it may) or `dropped` (the reply could not
 * be used). After `dropped` do not run the task again by itself: tell the user it did not work. In a
 * loop of your own, `heldBack` here has the last step's refusals; the ones before it came with each
 * `Act`.
 */
export interface Stop {
  kind: 'stop';
  reason: 'done' | 'gave_up' | 'not_sent' | 'stuck' | 'step_limit' | 'dropped';
  heldBack: HeldBack[];
}

export type Step = Act | Stop;

/** How a task on a browser ended. */
export interface ScribeResult {
  stop: Stop;
  /** Whether the model says the task is complete. */
  done: boolean;
  /** Pages sent to the service. */
  pages: number;
  /** Calls made in the browser. */
  calls: number;
  /** Everything the device's checks held back along the way. */
  heldBack: HeldBack[];
  /** What the browser could not carry out, one line a failed call. */
  browserErrors: string[];
  /** What the task did that nobody asked for, a sentence each: a form or a link it stopped as
   * it left. */
  notes: string[];
  /** What lay over what was to be pressed, in a sentence, where something did: the likely
   * reason a task got no further. */
  inTheWay?: string;
}

export interface TaskOptions {
  /** Kinds of vault value the task may use beyond what its wording asks for: `login`,
   * `card`, `address`, `name`, `email`, `phone`, `birth`. No wording gives leave to use a
   * payment card: that takes `card` here. */
  allow?: string[];
  /** Give the model the whole page instead of the form cut out of it. */
  wholePage?: boolean;
  /** The most pages the task sends (8 unless said). */
  maxSteps?: number;
  /** With `false` no button is pressed, whatever the task says: the form is filled, and the run ends
   * with `not_sent`. This is the sure way to say it; "don't submit it" in the task is read too, but
   * not every wording is understood. */
  submit?: boolean;
  /** The session to use; without it this device's open one is, and is waited for. */
  session?: Session;
}

interface StepJson {
  stop?: Stop['reason'];
  calls?: { action: string; tool: string; arguments: Record<string, unknown>; look_again?: boolean }[];
  refused?: HeldBack[];
}

function stepOf(json: string): Step {
  const given = JSON.parse(json) as StepJson;
  const heldBack = given.refused ?? [];
  if (given.stop) return { kind: 'stop', reason: given.stop, heldBack };
  const calls = (given.calls ?? []).map((call) => new Call(call.action, call.tool, call.arguments, call.look_again ?? false));
  return { kind: 'act', calls, heldBack };
}

/** One thing the user asked for, as a loop of steps on a page. */
export class ScribeTask {
  readonly #around: Surroundings;
  readonly #scribe: Scribe;
  readonly #text: string;
  readonly #vault: Vault;
  readonly #options: TaskOptions;
  #session?: Session;
  #native?: Module.Form;

  /** @internal */
  constructor(around: Surroundings, scribe: Scribe, text: string, vault: Vault, options: TaskOptions) {
    this.#around = around;
    this.#scribe = scribe;
    this.#text = text;
    this.#vault = vault;
    this.#options = options;
    this.#session = options.session;
  }

  async #task(): Promise<Module.Form> {
    if (this.#native) return this.#native;
    const wasm = await this.#around.devices.wasm();
    const options = JSON.stringify({
      whole_page: this.#options.wholePage ?? false,
      allow: this.#options.allow ?? [],
      max_steps: this.#options.maxSteps,
      submit: this.#options.submit ?? true,
    });
    this.#native = module(() => new wasm.Form(this.#text, this.#vault.json(), options));
    return this.#native;
  }

  /** The session the task's pages go to: this device's open one, waited for if it is not
   * ready yet. */
  async session(): Promise<Session> {
    this.#session ??= await this.#scribe.session();
    return this.#session;
  }

  /**
   * One step on a page.
   *
   * `snapshot` is the page as text (see `Browser.snapshot`). `look` looks at a control of
   * the live page (see `Look`); it is called for every control once the reply has come, just
   * before acting. `facts` is the same taken earlier, by the control's short id, for a saved
   * snapshot. A control nobody looked at is refused, and no login and no card is used where the
   * look does not say which frames the control is in (`Looked`).
   *
   * Resolves to an `Act` (make its calls in the browser, asking `pressRefused` before each
   * with `lookAgain`, tell `browserErrors` what failed, take a new
   * snapshot and step again) or a `Stop`. A network or server failure rejects. A session that
   * the task opened itself and that is over by now is asked for anew, once.
   */
  step(snapshot: string, options: { look?: Look; facts?: Record<string, string | Looked> } = {}): Promise<Step> {
    return this.#around.devices.during(() => this.#step(snapshot, options));
  }

  async #step(snapshot: string, options: { look?: Look; facts?: Record<string, string | Looked> }): Promise<Step> {
    if (options.look && options.facts) throw new UnusableError('give look or facts, not both');
    const task = await this.#task();
    // Nothing has to be set up first: a device never set up for the model is set up now.
    await this.#around.firstRun(this.#scribe.model);
    const own = this.#options.session === undefined;
    const script = (await this.#around.devices.wasm()).probe();
    const { look, facts } = options;
    // The whole step is the library's: the page read and sealed, counted under its key,
    // sent, its reply opened and judged, and every control looked at once the reply has
    // come, whether or not it opened. What is given here is how a control is looked at.
    const looked = look ? (target: string) => look(target, script) : (_target: string, id: string) => facts?.[id];
    const go = async () => stepOf(await this.#scribe.stepped(await this.session(), task, snapshot, looked));
    return go().catch((failure: unknown) => {
      if (!own || !(failure instanceof RefusedError) || failure.code !== 'session_not_ready') throw failure;
      this.#session = undefined;
      return go();
    });
  }

  /**
   * For a loop of your own: stop what would take something typed to a place it may not go
   * (`Browser.guard`). Resolves to what takes the hold off again, which is to be called when the
   * loop is over. `run` does this by itself. On a browser that cannot do it, nothing happens.
   */
  async guard(browser: Browser): Promise<() => Promise<void>> {
    const task = await this.#task();
    const off = await this.#browsed(async () => browser.guard?.((request) => task.leaveRefused(request.url, request.contentType, request.body)), NotGuardedError);
    return async () => void (off && (await this.#browsed(off)));
  }

  /**
   * For a call with `lookAgain`, just before it is made: looks at its control once more
   * (`look` as for `step`) and resolves to `undefined` if the press may be made, or to what
   * was held back and why; then do not make it. `run` does this by itself.
   */
  async pressRefused(call: Call, look: Look): Promise<HeldBack | undefined> {
    const task = await this.#task();
    const script = (await this.#around.devices.wasm()).probe();
    const looked = await look(String(call.arguments.target), script);
    const { answer, frames } = typeof looked === 'object' ? looked : { answer: looked, frames: undefined };
    const why = task.pressRefused(call.action, answer, frames);
    return why === undefined ? undefined : { action: call.action, why };
  }

  /** What the browser said went wrong with the calls of the step just made, one text a
   * failed call: the call's `action`, a colon and the error. The model reads which kind of
   * trouble each was, and nothing of the browser driver's words. Resolves to what it reads, a
   * line for each, which is what to show or log. */
  async browserErrors(errors: string[]): Promise<string[]> {
    return (await this.#task()).browserErrors(errors);
  }

  /** Run the task on a browser until it stops. A page that is closed, or cannot be read,
   * throws `BrowserError` before a session is asked for. */
  run(browser: Browser): Promise<ScribeResult> {
    return this.#around.devices.during(() => this.#run(browser));
  }

  async #run(browser: Browser): Promise<ScribeResult> {
    // Read first: a session may start a machine, which takes minutes, and this page is what
    // it would be for.
    let snapshot: string;
    try {
      snapshot = await browser.snapshot();
    } catch {
      // (Not why: the driver's error may have in it what the page has.)
      throw new BrowserError(UNREADABLE);
    }
    await this.session();
    // From before the first thing is typed until the task is over.
    const letGo = await this.guard(browser);
    try {
      return await this.#loop(browser, snapshot);
    } finally {
      await letGo();
    }
  }

  async #loop(browser: Browser, snapshot: string): Promise<ScribeResult> {
    const heldBack = new Map<string, HeldBack>();
    const hold = (items: HeldBack[]) => items.forEach((item) => heldBack.set(`${item.action}\n${item.why}`, item));
    const browserErrors: string[] = [];
    let calls = 0;
    const look: Look = (target, script) => this.#browsed(() => browser.probe(target, script));
    for (;;) {
      const step = await this.step(snapshot, { look });
      hold(step.heldBack);
      if (step.kind === 'stop') {
        const pages = await this.pagesSent();
        const task = await this.#task();
        const inTheWay = task.inTheWay();
        return {
          stop: step,
          done: step.reason === 'done',
          pages,
          calls,
          heldBack: [...heldBack.values()],
          browserErrors,
          notes: task.notes(),
          ...(inTheWay === undefined ? {} : { inTheWay }),
        };
      }
      const errors: string[] = [];
      for (const call of step.calls) {
        if (call.lookAgain) {
          const refused = await this.pressRefused(call, look);
          if (refused) {
            hold([refused]);
            continue;
          }
        }
        try {
          await this.#browsed(() => browser.call(call.tool, call.arguments));
          calls += 1;
        } catch (failure) {
          // (Without its hold the task is over: `NotGuardedError`.)
          if (!(failure instanceof BrowserError)) throw failure;
          // The model reads what went wrong and tries again.
          errors.push(`${call.action}: ${failure.message}`);
        }
      }
      browserErrors.push(...(await this.browserErrors(errors)));
      snapshot = await this.#browsed(() => browser.snapshot());
    }
  }

  /** Something the browser is asked for: what its driver throws goes no further than here. */
  async #browsed<T>(work: () => Promise<T>, kind?: typeof NotGuardedError): Promise<T> {
    try {
      return await work();
    } catch (failure) {
      throw browserError(await this.#around.devices.wasm(), failure, kind);
    }
  }

  /** Why the task has stopped, or `undefined` while it runs. */
  async stopped(): Promise<Stop | undefined> {
    const said = (await this.#task()).stopped();
    const stop = said === undefined ? undefined : stepOf(said);
    return stop?.kind === 'stop' ? stop : undefined;
  }

  async pagesSent(): Promise<number> {
    return (await this.#task()).sent;
  }

  /** The kinds of vault value the task may use: read off its wording, plus `allow`. `card`
   * is among them only where `allow` named it. */
  async allowed(): Promise<string[]> {
    return (await this.#task()).allowed();
  }

  /** What the model proposed at the last step, before the device's checks. */
  async said(): Promise<{ labels: string[]; actions: string[] } | undefined> {
    const said = (await this.#task()).said();
    return said === undefined ? undefined : JSON.parse(said);
  }
}

/** `client.scribe`: a browser agent that fills in the forms of a page. */
export class Scribe extends Model {
  /** @internal */
  constructor(around: Surroundings) {
    super('scribe', around);
  }

  /** @internal One step of a task, by this model's device. */
  stepped(
    session: Session,
    task: Module.Form,
    snapshot: string,
    look: (target: string, id: string) => ReturnType<Look> | string | Looked | undefined,
  ): Promise<string> {
    return this.request<string>((device) => device.step(session.json(), task, snapshot, look));
  }

  /**
   * A task in the user's words, with the vault it may type from.
   *
   * What the task may use is read off its wording, in English: "Sign in to my Acme account."
   * may use the login saved for the page's site and nothing else. `allow` names kinds of
   * value it may use as well; a wording that is not understood allows nothing until `allow`
   * says what. No wording gives leave to use a payment card: that takes `allow: ['card']`. A
   * kind the task rules out ("don't use my phone number") is not used, whatever `allow` names. With
   * `submit: false` the form is filled and never sent, and the run ends with `not_sent`; a task that
   * says so in words Scribe understands does the same.
   */
  task(text: string, vault: Vault = new Vault({}), options: TaskOptions = {}): ScribeTask {
    return new ScribeTask(this.around, this, text, vault, options);
  }

  /** Run a task on a browser until it stops: `task(...).run(browser)`. */
  async run(browser: Browser, text: string, vault?: Vault, options?: TaskOptions): Promise<ScribeResult> {
    return this.task(text, vault, options).run(browser);
  }
}
