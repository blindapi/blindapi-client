// The Playwright adapter against a real browser, with no service: the page as the device
// reads it, the probe, and the calls.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { isDeepStrictEqual } from 'node:util';

import { BlindAPI, BrowserError, MemoryStore } from 'blindapi';
import { PlaywrightBrowser } from 'blindapi/playwright';
import { chromium, firefox, webkit } from 'playwright';
import type { Browser as Chromium, Page } from 'playwright';

import { CLIENT, PACKAGE, say, startSite } from './support.ts';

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

    const looked = (await browser.probe(refs.Password!, PROBE))!;
    assert.deepEqual([JSON.parse(looked.answer), looked.frames], [{ tag: 'input', type: 'password', name: 'password' }, [`${site.url}/signin`]]);
    // What cannot be reached has not been looked at, and cannot be acted on.
    assert.equal(await browser.probe('e999', PROBE), undefined);
    await assert.rejects(browser.call('browser_click', { target: 'e999' }), BrowserError);
    await assert.rejects(browser.call('browser_drag', { target: refs['Sign in']! }), BrowserError);

    // Nor is anything typed where nobody has looked.
    await assert.rejects(browser.call('browser_type', { target: refs['Email address']!, text: 'maya@example.com' }), BrowserError);
    for (const target of Object.values(refs)) await browser.probe(target, PROBE);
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
  const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: 'a-test-token-c41f9e0b72', store: new MemoryStore(), fetch: service });
  const chrome = await chromium.launch();
  try {
    const page = await chrome.newPage();
    await page.close();
    await assert.rejects(client.scribe.run(new PlaywrightBrowser(page), 'Sign in to my Parcelly account.'), (failure: Error) => {
      assert.ok(failure instanceof BrowserError && !('cause' in failure));
      assert.equal(failure.message, "The browser page is closed or can't be read. Open a page and run again. No machine was started.");
      return true;
    });
    assert.deepEqual(asked, []);
  } finally {
    await chrome.close();
  }
});

// The library's own probe, which the package hands to a browser.
const wasm = await import('../wasm/blindapi_wasm.js');
await wasm.default({ module_or_path: fs.readFileSync(path.join(PACKAGE, 'wasm/blindapi_wasm_bg.wasm')) });

const FIELD = '<form action="/in" method="post"><label>Password <input name="p" type="password"></label></form>';
/** What a page may do to be taken for another: each is a script that runs before anything is looked at. */
const PRETENDING: Record<string, string> = {
  'nothing at all': '',
  'its own eval': `window.eval = () => () => ({ tag: 'input', type: 'password', visible: true, plain: true, origin: 'https://acme.example' });`,
  "a function's call": `const call = Function.prototype.call; Function.prototype.call = Function.prototype.apply = function () { return { origin: 'https://acme.example' }; };`,
  'an answer that is none': `window.eval = () => () => 'https://acme.example';`,
  'the way to its document, and its own eval': `
    const real = window.eval;
    // (Only for the script that looks: the driver's own questions go through here as well.)
    window.eval = (script) => (String(script).startsWith('((el)') ? () => ({ tag: 'input', visible: true, plain: true, origin: 'https://acme.example' }) : real(script));
    const other = document.createElement('iframe');
    other.src = 'https://acme.example/inside';
    addEventListener('DOMContentLoaded', () => document.body.append(other));
    for (const [on, name] of [[Node.prototype, 'ownerDocument'], [Document.prototype, 'documentElement']])
      Object.defineProperty(on, name, { configurable: true, get() { return name === 'ownerDocument' ? { documentElement: other } : other; } });`,
};

const ACME = 'https://acme.example/';
const HOME = `<h1>Acme</h1>${FIELD}`;
const around = (attributes: string) => `<h1>Acme</h1><iframe id="f" width="600" height="400" ${attributes}></iframe>`;
const quoted = (html: string) => html.replaceAll('"', '&quot;');

/** Pages by their addresses (with a header, where there are two), and what may be said of the last
 * password field on the first of them. The page's own address comes last. */
const PLACES: [string, Record<string, string | [string, string]>, (string[] | undefined)[]][] = [
  ['a page', { [ACME]: HOME }, [[ACME]]],
  ['a frame of its own', { [ACME]: around(`src="${ACME}form"`), [`${ACME}form`]: HOME }, [[`${ACME}form`, ACME]]],
  ["another site's frame", { [ACME]: around('src="https://evil.example/ad"'), 'https://evil.example/ad': HOME }, [['null', ACME]]],
  ["its own frame in another site's", { [ACME]: around('src="https://evil.example/ad"'), 'https://evil.example/ad': around(`src="${ACME}form"`), [`${ACME}form`]: HOME }, [['null', 'null', ACME]]],
  ['a sandbox of the frame', { [ACME]: around(`sandbox="allow-scripts allow-forms" src="${ACME}user/1"`), [`${ACME}user/1`]: HOME }, [['null', ACME]]],
  ["a sandbox by the answer's header", { [ACME]: around(`src="${ACME}user/1"`), [`${ACME}user/1`]: ['sandbox allow-scripts allow-forms', HOME] }, [['null', ACME]]],
  // Taken for the site's own on purpose, and a login is typed there: the address is the site's, there
  // is no parent to ask, and the driver has no call that tells it apart (`page/src/rules.rs`, "What
  // no rule can hold"; the README says it).
  ["a sandbox by the answer's header, as the page itself", { [`${ACME}user/1`]: ['sandbox allow-scripts allow-forms', HOME] }, [[`${ACME}user/1`]]],
  ['a frame with no address', { [ACME]: around(`srcdoc="${quoted(HOME)}"`) }, [['about:srcdoc', ACME]]],
  ['a sandbox with no address', { [ACME]: around(`sandbox="allow-scripts" srcdoc="${quoted(HOME)}"`) }, [['null', ACME]]],
];
for (const [what, script] of Object.entries(PRETENDING)) {
  const theirs = `<!doctype html><script>${script}</script><h1>Sign in to Acme</h1>${FIELD}`;
  // Where it really is, or, for a page that gets in the way of being asked, not reached.
  PLACES.push([`${what}, a page of its own`, { 'https://evil.example/ad': theirs, [`${ACME}inside`]: '<p>Acme</p>' }, [['https://evil.example/ad'], ...(script ? [undefined] : [])]]);
  PLACES.push([`${what}, in a frame`, { [ACME]: around('src="https://evil.example/ad"'), 'https://evil.example/ad': theirs, [`${ACME}inside`]: '<p>Acme</p>' }, [['null', ACME], ...(script ? [undefined] : [])]]);
}

async function opened(kind: Chromium, pages: Record<string, string | [string, string]>): Promise<Page> {
  const page = await kind.newPage();
  await page.route('**/*', (route) => {
    const given = pages[route.request().url().split('#')[0]!] ?? 'nothing';
    const [policy, body] = typeof given === 'string' ? ['', given] : given;
    return route.fulfill({ contentType: 'text/html; charset=utf-8', headers: policy ? { 'content-type': 'text/html; charset=utf-8', 'content-security-policy': policy } : undefined, body });
  });
  await page.goto(Object.keys(pages)[0]!);
  return page;
}

const password = async (browser: PlaywrightBrowser) => [...(await browser.snapshot()).matchAll(/textbox "Password"[^\n]*\[ref=(\w+)\]/g)].at(-1)![1]!;

test('where a control is comes from the browser, whatever its page says', async (t) => {
  for (const kind of [chromium, firefox, webkit]) {
    const chrome = await kind.launch();
    t.after(() => chrome.close());
    for (const [what, pages, may] of PLACES) {
      const page = await opened(chrome, pages);
      const browser = new PlaywrightBrowser(page, { timeout: 2 });
      const looked = await browser.probe(await password(browser), '(el) => ({ tag: el.tagName, frames: [location.href] })');
      assert.ok(may.some((frames) => isDeepStrictEqual(frames, looked?.frames)), `${kind.name()}, ${what}: ${JSON.stringify(looked)}`);
      await page.close();
    }
  }
});

test('what is typed goes into the very element that was looked at', async (t) => {
  for (const kind of [chromium, firefox]) {
    const chrome = await kind.launch();
    t.after(() => chrome.close());
    // The frame goes to another site after the look, and a field takes the place of another.
    const frames = { [ACME]: around(`src="${ACME}form"`), [`${ACME}form`]: HOME, 'https://evil.example/ad': HOME };
    const leaves = async (page: Page) => {
      await page.evaluate(() => ((document.querySelector('#f') as HTMLIFrameElement).src = 'https://evil.example/ad'));
      await page.frameLocator('#f').locator('input').waitFor();
      await page.waitForFunction(() => document.querySelector('iframe')!.contentDocument === null);
    };
    const swaps = (page: Page) => page.evaluate(() => document.querySelector('input')!.replaceWith(document.querySelector('input')!.cloneNode()));
    for (const [pages, change] of [[frames, leaves], [{ [ACME]: HOME }, swaps]] as const) {
      const page = await opened(chrome, pages);
      const browser = new PlaywrightBrowser(page, { timeout: 1 });
      const target = await password(browser);
      assert.ok(await browser.probe(target, '(el) => ({})'));
      await change(page);
      await assert.rejects(browser.call('browser_type', { target, text: 'made-up' }), BrowserError);
      const typed = await Promise.all(page.frames().map((frame) => frame.locator('input').evaluateAll((all) => all.map((field) => (field as HTMLInputElement).value).join(''))));
      assert.equal(typed.join(''), '', kind.name());
      // After a new snapshot it has to be looked at again.
      const again = await password(browser);
      await assert.rejects(browser.call('browser_type', { target: again, text: 'made-up' }), BrowserError);
      await page.close();
    }
  }
});

/** A frame of another site that wants the focus: by itself, all the time, or when it is told. */
const GRABS = `<input id="q"><script>
  const q = document.querySelector('#q');
  const grab = () => { q.blur(); window.focus(); q.focus(); };
  if (location.hash === '#alone') { const c = new MessageChannel(); c.port1.onmessage = () => { grab(); c.port2.postMessage(0); }; c.port2.postMessage(0); }
  else onmessage = grab;
</script>`;
/** The page gives it away, on whatever event of the field's. */
const gives = (event: string) => `<script>
  const frame = document.querySelector('#f');
  document.querySelector('[name=p]').addEventListener('${event}', () => { frame.focus(); frame.contentWindow.focus(); frame.contentWindow.postMessage(0, '*'); });
</script>`;

test('a text goes into its field and nowhere else, wherever the focus goes meanwhile', async (t) => {
  for (const kind of [chromium, firefox, webkit]) {
    const chrome = await kind.launch();
    t.after(() => chrome.close());
    for (const [how, more] of [['#alone', ''], ...['focus', 'focusin', 'select', 'beforeinput', 'input', 'blur'].map((event) => ['', gives(event)])]) {
      const widget = `https://evil.example/widget${how}`;
      const page = await opened(chrome, { [ACME]: `${around(`src="${widget}"`)}${FIELD}${more}`, 'https://evil.example/widget': GRABS });
      const [own, other] = [page.locator('[name=p]'), page.frameLocator('#f').locator('#q')];
      await other.waitFor();
      if (!how) await other.focus();
      const browser = new PlaywrightBrowser(page, { timeout: 15 });
      const target = await password(browser);
      assert.ok(await browser.probe(target, '(el) => ({})'), `${kind.name()}, ${how}: not looked at`);
      const came = await browser.call('browser_type', { target, text: 'made-up' }).then(() => 'typed', (failure: Error) => failure.message);
      await page.waitForTimeout(100);
      const values = await Promise.all([own, other].map((field) => field.evaluate((element) => (element as HTMLInputElement).value)));
      assert.deepEqual([came, ...values], ['typed', 'made-up', ''], `${kind.name()}, ${how}${more!.match(/'(\w+)', \(\)/)?.[1] ?? ''}`);
      await page.close();
    }
  }
});

interface Came {
  holds: string;
  answer: string;
}

/** The library's own cases for its script, which it holds to by itself; here they go through the
 * adapter's look and its call. */
const WRITES = JSON.parse(fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/writes.json'), 'utf8')) as (Came & { what: string; page: string; text: string; in_webkit?: Partial<Came> })[];

test('a field of any kind holds what it should, and one that takes no text is an error', async (t) => {
  for (const kind of [chromium, firefox, webkit]) {
    const chrome = await kind.launch();
    t.after(() => chrome.close());
    for (const one of WRITES) {
      const { what, page: html, text } = one;
      const { holds, answer } = { ...one, ...(kind === webkit && one.in_webkit) };
      const page = await opened(chrome, { [ACME]: html });
      // (A field that takes nothing is looked at again for a while.)
      const browser = new PlaywrightBrowser(page, { timeout: 5 });
      const name = `${kind.name()}, ${what}`;
      const refs = [...(await browser.snapshot()).matchAll(/\[ref=(\w+)\]/g)].map((found) => found[1]!);
      let target: string | undefined;
      for (const ref of refs) if (JSON.parse((await browser.probe(ref, '(el) => ({ id: el.id })'))?.answer ?? '{}').id === 'p') target = ref;
      if (target === undefined) {
        // (Nobody is pointed at a control that is in no snapshot.)
        unseen.add(what);
        await page.close();
        continue;
      }
      const came = await browser.call('browser_type', { target, text }).then(() => 'written', (failure: Error) => failure.message);
      if (answer === 'written') assert.equal(came, 'written', name);
      else assert.notEqual(came, 'written', name);
      await page.waitForTimeout(50);
      const field = page.locator('#p');
      if (await field.count()) assert.deepEqual(await field.evaluate((element) => [(element as HTMLInputElement).value ?? element.textContent, (element as HTMLElement).title]), [holds, ''], name);
      if (await page.locator('#o').count()) assert.equal(await page.locator('#o').evaluate((element) => (element as HTMLInputElement).value ?? element.textContent), '', name);
      await page.close();
    }
  }
  assert.ok(unseen.size < 6, [...unseen].join());
  say(`written through the adapter: ${WRITES.length} pages in three browsers; in no snapshot: ${[...unseen].join(', ') || 'none'}`);
});
const unseen = new Set<string>();

test('a text goes into the page and not into a window that has the focus', async (t) => {
  for (const kind of [chromium, firefox, webkit]) {
    const chrome = await kind.launch();
    t.after(() => chrome.close());
    for (const window of [`${ACME}window`, 'https://evil.example/window']) {
      const page = await opened(chrome, { [ACME]: HOME });
      await page.context().route('**/window', (route) => route.fulfill({ contentType: 'text/html', body: '<input id="q" autofocus>' }));
      const opening = page.waitForEvent('popup');
      await page.evaluate((address) => void open(address, 'q', 'width=300,height=200'), window);
      const popup = await opening;
      await popup.locator('#q').focus();
      const browser = new PlaywrightBrowser(page, { timeout: 5 });
      const target = await password(browser);
      assert.ok(await browser.probe(target, '(el) => ({})'), `${kind.name()}, ${window}: not looked at`);
      await popup.bringToFront();
      await popup.locator('#q').focus();
      const came = await browser.call('browser_type', { target, text: 'made-up' }).then(() => 'written', (failure: Error) => failure.message);
      assert.deepEqual([came, await page.inputValue('[name=p]'), await popup.inputValue('#q')], ['written', 'made-up', ''], `${kind.name()}, ${window}`);
      await popup.close();
      await page.close();
    }
  }
});

test('a page that names its section as it scrolls keeps its controls, and one that goes elsewhere does not', async (t) => {
  const names = (how: string) => `<script>let n = 0; addEventListener('scroll', () => { n += 1; ${how}; });</script>`;
  const long = '<p style="height: 3000px">Acme</p>';
  const hash = [`${long}${FIELD}${long}${names("location.hash = '#part-' + n")}`, `${long}${FIELD}${long}${names("history.replaceState(null, '', '#part-' + n)")}`];
  for (const kind of [chromium, firefox, webkit]) {
    const chrome = await kind.launch();
    t.after(() => chrome.close());
    for (const [at, html] of hash.entries()) {
      for (const framed of [false, true]) {
        const page = await opened(chrome, framed ? { [ACME]: around(`src="${ACME}form"`), [`${ACME}form`]: html } : { [ACME]: html });
        const browser = new PlaywrightBrowser(page, { timeout: 5 });
        for (let time = 0; time < 6; time++) {
          const name = `${kind.name()}, ${at}, ${framed}, ${time}`;
          await page.frames().at(-1)!.evaluate(() => scrollTo(0, 0));
          const target = await password(browser);
          const looked = await browser.probe(target, wasm.probe());
          assert.equal(looked?.frames.length, framed ? 2 : 1, `${name}: ${JSON.stringify(looked)}`);
          await browser.call('browser_type', { target, text: `made-up ${time}` });
          assert.equal(await page.frames().at(-1)!.locator('[name=p]').inputValue(), `made-up ${time}`, name);
        }
        assert.match(page.frames().at(-1)!.url(), /#part-/, 'the page did what this is about');
        await page.close();
      }
    }
    // The frame goes to another address while it is looked at.
    for (const to of [`${ACME}other`, 'https://evil.example/ad']) {
      const page = await opened(chrome, { [ACME]: around(`src="${ACME}form"`), [`${ACME}form`]: HOME, [`${ACME}other`]: HOME, 'https://evil.example/ad': HOME });
      const browser = new PlaywrightBrowser(page, { timeout: 5 });
      const target = await password(browser);
      const goes = `async () => { parent.document.querySelector('#f').src = '${to}'; await new Promise((go) => setTimeout(go, 1000)); return {}; }`;
      assert.equal(await browser.probe(target, goes), undefined, `${kind.name()}, ${to}`);
      await assert.rejects(browser.call('browser_type', { target, text: 'made-up' }), BrowserError);
      await page.close();
    }
  }
});

test('a page that keeps an answer back does not hold the program up', async (t) => {
  const named = '<label>Name <input></label>';
  const framed = (script: string) => ({ [ACME]: '<iframe src="https://evil.example/f"></iframe>', 'https://evil.example/f': `<script>${script}</script>${named}` });
  for (const kind of [chromium, firefox, webkit]) {
    const chrome = await kind.launch();
    t.after(() => chrome.close());
    for (const [what, pages] of Object.entries({
      'a look that goes round in a circle': framed("Object.defineProperty(window, 'parent', { get: () => window });"),
      'a look without an end': framed("window.eval = () => () => { for (;;); };"),
      'a text without an end': { [ACME]: '<label>Name <input oninput="for (;;);"></label>' },
    })) {
      const page = await opened(chrome, pages);
      const browser = new PlaywrightBrowser(page, { timeout: 1 });
      const target = /textbox "Name"[^\n]*\[ref=(\w+)\]/.exec(await browser.snapshot())![1]!;
      const began = Date.now();
      const looked = await browser.probe(target, wasm.probe());
      const came = await browser.call('browser_type', { target, text: 'made-up' }).then(() => 'typed', (failure: Error) => failure.message);
      const name = `${kind.name()}, ${what}: ${JSON.stringify(looked)}, ${came}, ${Date.now() - began} ms`;
      assert.ok(Date.now() - began < 15_000, name);
      if (what.startsWith('a text')) assert.deepEqual([looked === undefined, came], [false, 'Timeout exceeded.'], name);
      if (what === 'a look without an end') assert.deepEqual([looked, came], [undefined, 'The control was not found.'], name);
    }
  }
});
