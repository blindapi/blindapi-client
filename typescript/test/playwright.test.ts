// The Playwright adapter against a real browser, with no service: the page as the device
// reads it, the probe, and the calls.

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { BlindAPI, BrowserError, MemoryStore } from 'blindapi';
import { PlaywrightBrowser } from 'blindapi/playwright';
import { chromium } from 'playwright';

import { startSite } from './support.ts';

// The probe as the library hands it to whoever looks: a function of one element.
const PROBE = `(el) => ({ tag: el.tagName.toLowerCase(), type: el.type, name: el.getAttribute('name') })`;

test('a page is read, looked at and acted on', async () => {
  const site = await startSite();
  const chrome = await chromium.launch();
  try {
    const page = await chrome.newPage();
    await page.goto(`${site.url}/signin`);
    const browser = new PlaywrightBrowser(page, { timeout: 1 });
    const snapshot = await browser.snapshot();
    assert.match(snapshot, /^### Page\n- Page URL: http:\/\/127\.0\.0\.1:\d+\/signin\n- Page Title: Sign in to Parcelly · Parcelly\n### Snapshot\n```yaml\n[^]*\n```$/);
    // The browser's reference for each control, by its name.
    const refs = Object.fromEntries([...snapshot.matchAll(/- (?:textbox|button) "([^"]+)" \[ref=(\w+)\]/g)].map((found) => [found[1]!, found[2]!]));
    assert.deepEqual(Object.keys(refs), ['Email address', 'Password', 'Sign in']);

    assert.deepEqual(JSON.parse((await browser.probe(refs.Password!, PROBE))!), { tag: 'input', type: 'password', name: 'password' });
    // What cannot be reached has not been looked at, and cannot be acted on.
    assert.equal(await browser.probe('e999', PROBE), undefined);
    await assert.rejects(browser.call('browser_click', { target: 'e999' }), BrowserError);
    await assert.rejects(browser.call('browser_drag', { target: refs['Sign in']! }), BrowserError);

    await browser.call('browser_type', { target: refs['Email address']!, text: 'maya@example.com' });
    await browser.call('browser_type', { target: refs.Password!, text: 'made-up' });
    await browser.call('browser_click', { target: refs['Sign in']! });
    assert.ok((await browser.snapshot()).includes('Welcome back to Parcelly.'));
    assert.deepEqual(site.submitted, [{ email: 'maya@example.com', password: 'made-up' }]);
  } finally {
    await chrome.close();
    await site.close();
  }
});

test('a closed page is noticed before anything is asked of the service', async () => {
  // A session may start a machine, which takes minutes: not for a page nobody can read.
  const asked: string[] = [];
  const service: typeof fetch = async (input) => {
    asked.push(String(input));
    throw new TypeError('nothing is to be asked');
  };
  const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: 'made-up', store: new MemoryStore(), fetch: service });
  const chrome = await chromium.launch();
  try {
    const page = await chrome.newPage();
    await page.close();
    await assert.rejects(client.scribe.run(new PlaywrightBrowser(page), 'Sign in to my Parcelly account.'), (failure: Error) => {
      assert.ok(failure instanceof BrowserError && failure.cause instanceof Error);
      assert.equal(failure.message, "The browser page is closed or can't be read. Open a page and run again. No machine was started.");
      return true;
    });
    assert.deepEqual(asked, []);
  } finally {
    await chrome.close();
  }
});
