// Run a Scribe task on a Playwright page.
//
//     import { PlaywrightBrowser } from 'blindapi/playwright';
//
//     const result = await client.scribe.run(new PlaywrightBrowser(page), 'Sign in to my Acme account.', vault);
//
// Needs Playwright 1.56 or later.

import type { Locator, Page } from 'playwright-core';

import { BrowserError } from './scribe.js';
import type { Browser } from './scribe.js';

/** Milliseconds given to a navigation that a click started before the next page is read. */
const SETTLE_MS = 300;

function failed(error: unknown): BrowserError {
  return new BrowserError(error instanceof Error ? error.message : String(error));
}

/** A Playwright page as the browser of a task. `timeout` is the seconds one call in the
 * browser may take. */
export class PlaywrightBrowser implements Browser {
  readonly page: Page;
  readonly #timeout: number;

  constructor(page: Page, options: { timeout?: number } = {}) {
    this.page = page;
    this.#timeout = (options.timeout ?? 5) * 1000;
  }

  /** The page as Playwright MCP's `browser_snapshot` words it, which is what the device reads. */
  async snapshot(): Promise<string> {
    await this.page.waitForLoadState('load');
    const tree = await this.page.ariaSnapshot({ mode: 'ai' });
    const title = await this.page.title();
    return `### Page\n- Page URL: ${this.page.url()}\n- Page Title: ${title}\n### Snapshot\n\`\`\`yaml\n${tree}\n\`\`\``;
  }

  #element(target: string): Locator {
    return this.page.locator(`aria-ref=${target}`);
  }

  async probe(target: string, script: string): Promise<string | undefined> {
    try {
      // The script is a function's source; Playwright evaluates text as an expression, so
      // the function is called where it is evaluated.
      const result = await this.#element(target).evaluate(
        (element, source) => (0, eval)(`(${source})`)(element),
        script,
        { timeout: this.#timeout },
      );
      return JSON.stringify(result);
    } catch {
      // An element that cannot be reached has not been looked at, and is refused.
      return undefined;
    }
  }

  async call(tool: string, args: Record<string, unknown>): Promise<void> {
    const element = this.#element(String(args.target));
    const timeout = this.#timeout;
    try {
      if (tool === 'browser_type') {
        await element.fill(String(args.text), { timeout });
      } else if (tool === 'browser_select_option') {
        await element.selectOption(args.values as string[], { timeout });
      } else if (tool === 'browser_click') {
        await element.click({ timeout });
        await this.page.waitForTimeout(SETTLE_MS);
      } else {
        throw new BrowserError(`this browser has no tool ${tool}`);
      }
    } catch (error) {
      throw error instanceof BrowserError ? error : failed(error);
    }
  }
}
