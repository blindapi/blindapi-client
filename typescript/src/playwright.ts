// Run a Scribe task on a Playwright page.
//
//     import { PlaywrightBrowser } from 'blindapi/playwright';
//
//     const result = await client.scribe.run(new PlaywrightBrowser(page), 'Sign in to my Acme account.', vault);
//
// Needs Playwright 1.59 or later.

import type { ElementHandle, Frame, Locator, Page, Route } from 'playwright-core';

import { load } from './read-module.js';
import { BrowserError, NotGuardedError, browserError } from './scribe.js';
import type { Browser, LeaveRefused, Looked } from './scribe.js';

/** Milliseconds given to a navigation that a click started before the next page is read. */
const SETTLE_MS = 300;
/** The calls it can make, by their names in Playwright MCP. */
const TOOLS = ['browser_type', 'browser_select_option', 'browser_click'];

/** Something Playwright is asked for. Its own errors go no further: they may repeat what was
 * typed, and one of ours says which kind of trouble it was. */
async function asked<T>(work: () => Promise<T>, kind?: typeof NotGuardedError): Promise<T> {
  try {
    return await work();
  } catch (failure) {
    throw browserError(await load(), failure, kind);
  }
}

/** What `work` gives, if it comes within so many milliseconds. What runs in the page has no end
 * of its own where the page does not let it come to one, and Playwright sets it none. */
async function within<T>(milliseconds: number, work: Promise<T>): Promise<T> {
  let ends: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => (ends = setTimeout(() => reject(new BrowserError('Timeout exceeded.')), milliseconds)));
  return Promise.race([work, late]).finally(() => clearTimeout(ends));
}

/** A Playwright page as the browser of a task.
 *
 * `timeout` is how many seconds each step of a call on a control may take; a look at a control may
 * take twice that as a whole. Reading the page can take longer: Playwright's own limits hold for
 * that. A call that ran out of time may still do its work on that control afterwards. */
export class PlaywrightBrowser implements Browser {
  readonly page: Page;
  readonly #timeout: number;
  /** The elements that were looked at since the last snapshot, by their targets. */
  readonly #looked = new Map<string, ElementHandle>();
  /** Puts the hold of `guard` before whatever routes were added since. */
  #putAnew?: () => Promise<void>;

  constructor(page: Page, options: { timeout?: number } = {}) {
    this.page = page;
    this.#timeout = (options.timeout ?? 5) * 1000;
  }

  /** The page as Playwright MCP's `browser_snapshot` words it, which is what the device reads. */
  async snapshot(): Promise<string> {
    for (const element of this.#looked.values()) void element.dispose().catch(() => undefined);
    this.#looked.clear();
    return asked(async () => {
      await this.page.waitForLoadState('load');
      const tree = await this.page.ariaSnapshot({ mode: 'ai' });
      const title = await within(this.#timeout, this.page.title());
      return `### Page\n- Page URL: ${this.page.url()}\n- Page Title: ${title}\n### Snapshot\n\`\`\`yaml\n${tree}\n\`\`\``;
    });
  }

  #element(target: string): Locator {
    return this.page.locator(`aria-ref=${target}`);
  }

  async probe(target: string, script: string): Promise<Looked | undefined> {
    void this.#looked.get(target)?.dispose().catch(() => undefined);
    this.#looked.delete(target);
    try {
      const [element, looked] = (await within(2 * this.#timeout, this.#look(target, script))) ?? [];
      if (element) this.#looked.set(target, element);
      return looked;
    } catch {
      // An element that cannot be reached has not been looked at, and is refused.
      return undefined;
    }
  }

  /** The probe runs in the page, so the page can answer in its place. Where the element is, is
   * therefore the driver's to say, and is told beside the answer. */
  async #look(target: string, script: string): Promise<[ElementHandle, Looked] | undefined> {
    // One element for all of it, whatever comes to stand in its place meanwhile.
    const element = await this.#element(target).elementHandle({ timeout: this.#timeout });
    // `ownerFrame` asks the page on its way, and can be told another frame. So the script runs
    // in the frame it names: the driver runs nothing on an element in a frame of another origin than
    // the element's, and says so before anything of the page's is asked. (One of the same origin
    // it takes. That is the same site, which is what the address is for.)
    const own = await element?.ownerFrame();
    if (!element || !own) return undefined;
    const around: Frame[] = [];
    for (let frame: Frame | null = own; frame; frame = frame.parentFrame()) around.push(frame);
    const addresses = around.map((frame) => frame.url());
    // The script is a function's source; Playwright evaluates text as an expression, so the
    // function is called where it is evaluated.
    const said: unknown = await own.evaluate(([element, source]) => (0, eval)(`(${source})`)(element), [element, script] as const);
    if (typeof said !== 'object' || said === null || Array.isArray(said)) return undefined;
    const frames: string[] = [];
    for (const [at, frame] of around.entries()) {
      // A document that the browser keeps from its parent (in a sandbox, or another site's) is
      // not its address's, as far as the page around it goes. The parent is asked, and is itself
      // only as good as its own address, which is in the list.
      const reached = frame.parentFrame() === null || (await (await frame.frameElement()).evaluate((frame) => (frame as HTMLIFrameElement).contentDocument != null)) === true;
      frames.push(reached ? addresses[at]! : 'null');
    }
    // One that went somewhere else meanwhile is not where it was looked at. (What comes after `#`
    // is a place in the same document. A page may change it as it scrolls, which the look does.)
    const place = (address: string) => address.split('#')[0];
    if (around.some((frame, at) => frame.isDetached() || place(frame.url()) !== place(addresses[at]!))) return undefined;
    return [element, { answer: JSON.stringify(said), frames }];
  }

  async call(tool: string, args: Record<string, unknown>): Promise<void> {
    if (!TOOLS.includes(tool)) throw new BrowserError(`this browser has no tool ${tool}`);
    // The element that was looked at, and none that is found anew: what stands there by now may
    // be another, on another site.
    const element = this.#looked.get(String(args.target));
    if (!element) throw new BrowserError('The control was not found.');
    const timeout = this.#timeout;
    if (this.#putAnew) await asked(this.#putAnew, NotGuardedError);
    await asked(async () => {
      if (tool === 'browser_type') {
        await this.#write(element, String(args.text));
      } else if (tool === 'browser_select_option') {
        await element.selectOption(args.values as string[], { timeout });
      } else {
        await element.click({ timeout });
        await this.page.waitForTimeout(SETTLE_MS);
      }
    });
  }

  /** The text goes into the element by the library's own script. Playwright's `fill` types through
   * the page's keyboard, and so into whatever has the focus by then, in another site's frame
   * too. There is no other way to type here on purpose. */
  async #write(element: ElementHandle, text: string): Promise<void> {
    const timeout = this.#timeout;
    await element.waitForElementState('visible', { timeout });
    // (Where it stays locked, the script says so.)
    await element.waitForElementState('editable', { timeout }).catch(() => undefined);
    const wasm = await load();
    const writes = element.evaluate((element, [source, text]) => (0, eval)(`(${source})`)(element, text) as unknown, [wasm.write(), text] as const);
    const came = await within(timeout, writes);
    // (The answer is the page's to give as well: what is none of the library's sentences is told as
    // an error, and not in its words.)
    if (came !== 'written') throw new BrowserError(wasm.trouble(String(came)));
  }

  /**
   * Asks `refused` of every navigation of the page, of its frames and of the windows it opens,
   * and stops the ones it gives a reason for; the page stays where it is. Every other request
   * goes on to the routes of your own, if you have any, as if this were not there.
   *
   * What Playwright does not show, this cannot stop: where a server redirects a form it was
   * sent, a request that a service worker of the site answers or sends (the README has the
   * setting that turns those off), what a page's script sends without going anywhere, and
   * anything after the hold is off. A route that the program adds meanwhile is asked before this
   * one until the next `call`.
   */
  async guard(refused: LeaveRefused): Promise<() => Promise<void>> {
    const [page, context] = [this.page, this.page.context()];
    // The program's other pages, and what they open, are no matter of this task.
    const others = new Set(context.pages().filter((one) => one !== page));
    const asks = async (route: Route) => {
      const request = route.request();
      let why: string | undefined;
      if (request.isNavigationRequest() && !(await this.#ofAnother(route, others))) {
        why = refused({ url: request.url(), contentType: request.headers()['content-type'], body: request.postDataBuffer() ?? undefined });
      }
      // (A page that was closed meanwhile sends nothing any more.) `aborted` leaves the page as
      // it is, where another word would put the browser's own page for an error in its place.
      await (why === undefined ? route.fallback() : route.abort('aborted')).catch(() => undefined);
    };
    // Playwright asks a page's own routes before the context's, and of each the one that was
    // added last. One of the program's may answer without passing on, so the hold is on the
    // pages as well, and is put there anew before each call.
    let off = async () => undefined as void;
    const put = async () => {
      const windows = [];
      for (const one of context.pages()) if (one === page || !(await this.#another(one, others))) windows.push(one);
      const hook = (route: Route) => asks(route);
      const [places, before] = [[context, ...windows], off];
      const takeOff = async () => {
        for (const place of places) await place.unroute('**/*', hook).catch(() => undefined);
      };
      try {
        for (const place of places) {
          await place.route('**/*', hook).catch((failure: unknown) => {
            // A window that was closed meanwhile sends nothing. Any other has to be held.
            if (place === context || place === page || !(place as Page).isClosed()) throw failure;
          });
        }
      } catch (failure) {
        // All of it: Playwright keeps a route that it failed to put there. What was held before
        // is held on, until the caller takes that off.
        await takeOff();
        throw failure;
      }
      off = takeOff;
      // The one before goes last, so that there is no moment without one.
      await before();
    };
    // (One that cannot be put there ends the task, here and before a call: it does not go on
    // without it.)
    await asked(put, NotGuardedError);
    this.#putAnew = put;
    return async () => {
      this.#putAnew = undefined;
      await off();
    };
  }

  /** Whether a request is of a page that the task's page did not open. One of a window that is
   * only about to open has no page yet, and is asked about. */
  async #ofAnother(route: Route, others: Set<Page>): Promise<boolean> {
    try {
      return await this.#another(route.request().frame().page(), others);
    } catch {
      return false;
    }
  }

  /** Whether a page is one of the program's others, or was opened by one of them. */
  async #another(one: Page, others: Set<Page>): Promise<boolean> {
    if (one === this.page || others.has(one)) return one !== this.page;
    const opener = await one.opener().catch(() => null);
    if (!opener || !others.has(opener)) return false;
    others.add(one);
    return true;
  }
}
