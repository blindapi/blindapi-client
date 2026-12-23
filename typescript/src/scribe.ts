// Scribe: fills in the forms of a web page with values from a vault on this device.
//
// A task is one thing the user asked for ("Sign in to my Acme account."). It runs as a loop
// of steps on a page: the page is read and encrypted here, the service computes on it
// without seeing it, the reply is opened here, and what it proposes is checked on this
// device before any of it reaches the caller. `ScribeTask.run` is that loop on a browser;
// `step` is one turn of it for a caller that drives the browser itself.

import type * as Module from '../wasm/blindapi_wasm.js';
import { UnusableError, module } from './errors.js';
import { Model } from './sessions.js';
import type { Session, Surroundings } from './sessions.js';

/** The browser could not carry out a call. Its first line is told to the model at the next
 * step, and the task goes on. */
export class BrowserError extends Error {
  override name = 'BrowserError';
}

/** What a run says when it cannot read the page it is to begin with. */
const UNREADABLE = "The browser page is closed or can't be read. Open a page and run again. No machine was started.";

/** What a task needs of a browser. `blindapi/playwright` has one for a Playwright page; any
 * other driver is these three methods. */
export interface Browser {
  /** The page as text: its address and its accessibility tree with a reference on every
   * element (the text of Playwright MCP's `browser_snapshot`). */
  snapshot(): Promise<string>;
  /** Run `script` (a function of one element, as JavaScript source) on the element `target`
   * refers to and give its result as JSON text, or `undefined` if the element cannot be
   * reached. */
  probe(target: string, script: string): Promise<string | undefined>;
  /** Carry out one call (a tool of Playwright MCP by name, with its arguments). Throws
   * `BrowserError` when the browser could not. */
  call(tool: string, args: Record<string, unknown>): Promise<void>;
}

/** Looks at one control of the page: given the browser's reference for it and the probe (a
 * function of one element, as JavaScript source), runs the probe on that element and gives
 * the result as JSON text, or `undefined` if it could not. `Browser.probe` is one. */
export type Look = (target: string, script: string) => Promise<string | undefined>;

/**
 * The values a task may type, and the sites each saved login belongs to.
 *
 * `values` maps keys such as `email`, `name.given` or `login.acme.password` to their values,
 * in the order given. `sites` says which domains a saved login is for: `{ acme:
 * ['acme.example'] }` lets `login.acme.*` be used on `acme.example` and hosts under it, and
 * nowhere else.
 *
 * The vault never leaves the device, and its values show in no log.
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
    return `Vault(${this.#values.length} entries)`;
  }

  toJSON(): { entries: number } {
    return { entries: this.#values.length };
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
 * `reason` is `done` (the task is complete), `gave_up` (the model cannot do it), `stuck`
 * (nothing can be carried out that would change the page; `heldBack` says what was refused),
 * `step_limit` (the task has sent as many pages as it may) or `dropped` (the reply could not
 * be used). After `dropped` do not run the task again by itself: tell the user it did not work.
 */
export interface Stop {
  kind: 'stop';
  reason: 'done' | 'gave_up' | 'stuck' | 'step_limit' | 'dropped';
  heldBack: HeldBack[];
}

export type Step = Act | Stop;

/** How a task on a browser ended. */
export interface ScribeResult {
  stop: Stop;
  /** Whether the task is complete. */
  done: boolean;
  /** Pages sent to the service. */
  pages: number;
  /** Calls made in the browser. */
  calls: number;
  /** Everything the device's checks held back along the way. */
  heldBack: HeldBack[];
  /** What the browser could not carry out, one line a failed call. */
  browserErrors: string[];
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
  /** The session to use; without it the account's open one is, and is waited for. */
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

function firstLine(error: Error): string {
  const lines = error.message.split('\n').map((line) => line.trim());
  return (lines.find((line) => line) ?? error.name).slice(0, 160);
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
    });
    this.#native = module(() => new wasm.Form(this.#text, this.#vault.json(), options));
    return this.#native;
  }

  /** The session the task's pages go to: the account's open one, waited for if it is not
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
   * snapshot. A control nobody looked at is refused.
   *
   * Resolves to an `Act` (make its calls in the browser, asking `pressRefused` before each
   * with `lookAgain`, tell `browserErrors` what failed, take a new snapshot and step again) or a `Stop`. A network or server failure rejects.
   */
  async step(snapshot: string, options: { look?: Look; facts?: Record<string, string> } = {}): Promise<Step> {
    if (options.look && options.facts) throw new UnusableError('give look or facts, not both');
    // Nothing has to be set up first: a device never set up for the model is set up now.
    await this.#around.firstRun(this.#scribe.model);
    const session = await this.session();
    const task = await this.#task();
    const script = (await this.#around.devices.wasm()).probe();
    const { look, facts } = options;
    // The whole step is the library's: the page read and sealed, counted under its key,
    // sent, its reply opened and judged, and every control looked at once the reply has
    // come, whether or not it opened. What is given here is how a control is looked at.
    const looked = look ? (target: string) => look(target, script) : (_target: string, id: string) => facts?.[id];
    return stepOf(await this.#scribe.stepped(session, task, snapshot, looked));
  }

  /**
   * For a call with `lookAgain`, just before it is made: looks at its control once more
   * (`look` as for `step`) and resolves to `undefined` if the press may be made, or to what
   * was held back and why; then do not make it. `run` does this by itself.
   */
  async pressRefused(call: Call, look: Look): Promise<HeldBack | undefined> {
    const task = await this.#task();
    const script = (await this.#around.devices.wasm()).probe();
    const why = task.pressRefused(call.action, await look(String(call.arguments.target), script));
    return why === undefined ? undefined : { action: call.action, why };
  }

  /** What the browser said went wrong with the calls of the step just made, one text a
   * failed call. The model reads them at the next step. */
  async browserErrors(errors: string[]): Promise<void> {
    (await this.#task()).browserErrors(errors);
  }

  /** Run the task on a browser until it stops. A page that is closed, or cannot be read,
   * throws `BrowserError` before a session is asked for. */
  async run(browser: Browser): Promise<ScribeResult> {
    // Read first: a session may start a machine, which takes minutes, and this page is what
    // it would be for.
    let snapshot: string;
    try {
      snapshot = await browser.snapshot();
    } catch (cause) {
      throw new BrowserError(UNREADABLE, { cause });
    }
    await this.session();
    const heldBack = new Map<string, HeldBack>();
    const hold = (items: HeldBack[]) => items.forEach((item) => heldBack.set(`${item.action}\n${item.why}`, item));
    const browserErrors: string[] = [];
    let calls = 0;
    const look: Look = (target, script) => browser.probe(target, script);
    for (;;) {
      const step = await this.step(snapshot, { look });
      hold(step.heldBack);
      if (step.kind === 'stop') {
        const pages = await this.pagesSent();
        return { stop: step, done: step.reason === 'done', pages, calls, heldBack: [...heldBack.values()], browserErrors };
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
          await browser.call(call.tool, call.arguments);
          calls += 1;
        } catch (failure) {
          if (!(failure instanceof BrowserError)) throw failure;
          // The model reads what went wrong and tries again.
          errors.push(`${call.action}: ${firstLine(failure)}`);
        }
      }
      browserErrors.push(...errors);
      await this.browserErrors(errors);
      snapshot = await browser.snapshot();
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
    look: (target: string, id: string) => string | undefined | Promise<string | undefined>,
  ): Promise<string> {
    return this.request<string>((device) => device.step(session.json(), task, snapshot, look));
  }

  /**
   * A task in the user's words, with the vault it may type from.
   *
   * What the task may use is read off its wording, in English: "Sign in to my Acme account."
   * may use the login saved for the page's site and nothing else. `allow` names kinds of
   * value it may use as well; a wording that is not understood allows nothing until `allow`
   * says what. No wording gives leave to use a payment card: that takes `allow: ['card']`.
   */
  task(text: string, vault: Vault = new Vault({}), options: TaskOptions = {}): ScribeTask {
    return new ScribeTask(this.around, this, text, vault, options);
  }

  /** Run a task on a browser until it stops: `task(...).run(browser)`. */
  async run(browser: Browser, text: string, vault?: Vault, options?: TaskOptions): Promise<ScribeResult> {
    return this.task(text, vault, options).run(browser);
  }
}
