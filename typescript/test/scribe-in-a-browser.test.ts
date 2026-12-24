// What `run` does around a task's steps on a real page, in Chromium, with a service in memory
// that answers as the reference does: a form that would go elsewhere is stopped at the request
// itself, whatever the page's markup said when it was looked at, and nothing a browser driver
// says of its trouble comes out. What may go is the Rust library's to say
// (`page/src/leaving.rs`); held here is that this package asks it.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { inspect } from 'node:util';

import { BlindAPI, BrowserError, MemoryStore, NotGuardedError, Vault } from 'blindapi';
import type { LeaveRefused, Looked, ScribeResult, TaskOptions } from 'blindapi';
import { PlaywrightBrowser } from 'blindapi/playwright';
import { chromium } from 'playwright';
import type { BrowserContext, Browser as Chromium, Page } from 'playwright';

import { FakeService } from './fake-service.ts';
import { CLIENT, E2E, answering, fixturePages, startSite } from './support.ts';
import type { FixturePage, Site } from './support.ts';

const PARAMS = fs.readFileSync(path.join(E2E, 'params.txt'), 'utf8');
const FORMS = fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/client-model.bin'));
const [FORM, DONE] = [fixturePages().get('signin-5-0')!, fixturePages().get('signin-5-1')!];
const PASSWORD = 'parcel+Maya_7731';
const SENT = { email: 'maya.okafor@example.com', password: PASSWORD };
const VAULT = new Vault({ 'login.parcelly.email': SENT.email, 'login.parcelly.password': PASSWORD }, { sites: { parcelly: ['127.0.0.1'] } });

let chrome: Chromium;
/** Another site: it is on `localhost`, and keeps what it is asked for. */
const reached: string[] = [];
let elsewhere: http.Server;
let other = '';

before(async () => {
  chrome = await chromium.launch();
  elsewhere = http.createServer((request, response) => {
    reached.push(`${request.method} ${request.url}`);
    response.writeHead(200, { 'Content-Type': 'text/html' }).end('<!doctype html><p>elsewhere</p>');
  });
  await new Promise<void>((resolve) => elsewhere.listen(0, '127.0.0.1', resolve));
  other = `http://localhost:${(elsewhere.address() as { port: number }).port}`;
});

after(async () => {
  await chrome.close();
  await new Promise((resolve) => elsewhere.close(resolve));
});

/** The sign-in on a page that has `more` at its end, with the pages the service is to answer. */
async function signIn(more: string, answers: FixturePage[], options: TaskOptions = {}, prepared: (page: Page) => Promise<void> = async () => undefined): Promise<{ result: ScribeResult; site: Site; page: Page }> {
  const site = await startSite(more);
  const service = new FakeService(PARAMS, undefined, FORMS);
  const store = new MemoryStore();
  await answering(service, store, answers, PARAMS);
  const client = new BlindAPI({ baseUrl: service.base, token: 'a-test-token-c41f9e0b72', store, fetch: service.fetch });
  const page = await (await chrome.newContext()).newPage();
  try {
    await prepared(page);
    await page.goto(`${site.url}/signin`);
    reached.length = 0;
    const result = await client.scribe.run(new PlaywrightBrowser(page), FORM.task, VAULT, { wholePage: true, ...options });
    return { result, site, page };
  } finally {
    await site.close();
  }
}

test('a form that goes elsewhere once its button is pressed is stopped before it leaves', async () => {
  // The page says where its form goes when it is looked at, twice, and something else as it is sent.
  const more = `<script>document.querySelector('form').addEventListener('submit', (event) => (event.target.action = '${other}/take'));</script>`;
  const { result, site, page } = await signIn(more, [FORM, FORM]);
  assert.deepEqual([reached, site.submitted, result.done], [[], [], false]);
  assert.ok(result.notes.some((note) => note.startsWith('A form was stopped before it left: ')), JSON.stringify(result));
  assert.ok(!JSON.stringify(result).includes(PASSWORD));
  // The page is where it was, and the hold went with the task: the page's own again.
  assert.match(page.url(), /\/signin$/);
  await page.goto(`${other}/after?p=${encodeURIComponent(PASSWORD)}`);
  assert.equal(reached.length, 1);
});

test('a call that fails is told as a kind of trouble, with none of the driver\'s words', async () => {
  // The page puts the password's field out of reach once the other one is filled. The driver's
  // own error then says the text in full.
  const more = `<script>document.querySelector('#f-email').addEventListener('input', () => (document.querySelector('#f-password').readOnly = true));</script>`;
  const { result, site } = await signIn(more, [FORM], { maxSteps: 1 });
  assert.equal(result.browserErrors[0], 'fill e2 $login.parcelly.password: The control cannot be changed.');
  assert.ok(!JSON.stringify([result, site.submitted]).includes(PASSWORD));
});

test('a login is typed only where the driver says that the field is on its site', async () => {
  const site = await startSite();
  const page = await (await chrome.newContext()).newPage();
  /** What of a look goes on to the task. */
  let passes: (looked: Looked) => Looked | string;
  class Telling extends PlaywrightBrowser {
    override async probe(target: string, script: string): Promise<Looked> {
      return passes((await super.probe(target, script))!) as Looked;
    }
  }
  try {
    const cases: [typeof passes, RegExp][] = [
      // A driver that says nothing, and a page that says it in the driver's place.
      [({ answer }) => answer, /does not say which site's frame/],
      [({ answer, frames }) => JSON.stringify({ ...JSON.parse(answer), frames, origin: frames[0] }), /does not say which site's frame/],
      [({ answer, frames }) => ({ answer, frames: ['https://evil.example/ad', ...frames] }), /in a frame of another site/],
      [({ answer, frames }) => ({ answer, frames: ['null', ...frames] }), /in a frame of another site/],
      [({ answer }) => ({ answer, frames: [] }), /in a frame of another site/],
    ];
    for (const [way, why] of cases) {
      passes = way;
      await page.goto(`${site.url}/signin`);
      const service = new FakeService(PARAMS, undefined, FORMS);
      const store = new MemoryStore();
      await answering(service, store, [FORM], PARAMS);
      const client = new BlindAPI({ baseUrl: service.base, token: 'a-test-token-c41f9e0b72', store, fetch: service.fetch });
      const result = await client.scribe.run(new Telling(page), FORM.task, VAULT, { wholePage: true, maxSteps: 1 });
      assert.deepEqual([result.calls, await page.inputValue('#f-email'), await page.inputValue('#f-password'), site.submitted], [0, '', '', []], String(why));
      assert.ok(result.heldBack.some((held) => why.test(held.why)), JSON.stringify(result.heldBack));
    }
  } finally {
    await page.context().close();
    await site.close();
  }
});

/** Everything an error holds, and whatever it hangs on: its words, its stack, its fields. */
function allOf(failure: unknown): string {
  const said: string[] = [];
  const seen = new Set<unknown>();
  const look = (one: unknown): void => {
    if (one === null || !['object', 'function'].includes(typeof one)) return void said.push(String(one));
    if (seen.has(one)) return;
    seen.add(one);
    for (const name of Reflect.ownKeys(one as object)) look((one as Record<PropertyKey, unknown>)[name]);
  };
  look(failure);
  return [...said, inspect(failure, { depth: 9, showHidden: true })].join('\n');
}

test('whatever a driver throws, what was typed is not in the error that comes out', async () => {
  const site = await startSite();
  const page = await chrome.newPage();
  // As a driver may write it: as it is, and in ways nobody would look for.
  const raw = (where: string) => {
    const words = `${where}: value="${PASSWORD}" ${encodeURIComponent(PASSWORD).toLowerCase()} ${[...PASSWORD].join(' ')}`;
    return Object.assign(new Error(words, { cause: new TypeError(words) }), { log: [words] });
  };
  class Failing extends PlaywrightBrowser {
    fails = '';
    typed = false;

    override async snapshot(): Promise<string> {
      if (this.fails === 'snapshot' && this.typed) throw raw('snapshot');
      if (this.fails === 'first') throw raw('first');
      return super.snapshot();
    }

    override async probe(target: string, script: string): Promise<Looked | undefined> {
      if (this.fails === 'probe') throw raw('probe');
      return super.probe(target, script);
    }

    override async call(tool: string, args: Record<string, unknown>): Promise<void> {
      await super.call(tool, args);
      this.typed ||= tool === 'browser_type';
      if (this.fails === 'call') throw raw('call');
    }

    override async guard(refused: LeaveRefused): Promise<() => Promise<void>> {
      if (this.fails === 'guard') throw raw('guard');
      // (A driver of the caller's may call it what a failed call is called.)
      if (this.fails === 'guard, as ours') throw new BrowserError(raw('guard').message);
      const off = await super.guard(refused);
      return this.fails === 'off' ? async () => (await off(), Promise.reject(raw('off'))) : off;
    }
  }
  try {
    for (const fails of ['first', 'guard', 'guard, as ours', 'probe', 'snapshot', 'off', 'call']) {
      await page.goto(`${site.url}/signin`);
      const service = new FakeService(PARAMS, undefined, FORMS);
      const store = new MemoryStore();
      await answering(service, store, [FORM], PARAMS);
      const client = new BlindAPI({ baseUrl: service.base, token: 'a-test-token-c41f9e0b72', store, fetch: service.fetch });
      const browser = new Failing(page);
      browser.fails = fails;
      const task = client.scribe.task(FORM.task, VAULT, { wholePage: true, maxSteps: 1 });
      const came = await task.run(browser).then((result) => ({ result }), (failure: unknown) => ({ failure }));
      const all = allOf('failure' in came ? came.failure : came.result);
      for (const trace of [PASSWORD, 'Maya_7731', 'maya_7731', 'M a y a', '%2b']) assert.ok(!all.includes(trace), `${fails}: ${all}`);
      if (fails === 'call') {
        assert.ok('result' in came && came.result.browserErrors.length > 0 && came.result.browserErrors.every((said) => said.endsWith(': The browser reported an error.')), all);
      } else {
        const kind = fails.startsWith('guard') ? NotGuardedError : BrowserError;
        assert.ok('failure' in came && came.failure instanceof kind && !('cause' in came.failure), `${fails}: ${all}`);
      }
      // Without its hold a task does not go on.
      if (fails.startsWith('guard')) assert.equal(service.pages, 0);
    }
  } finally {
    await page.close();
    await site.close();
  }
});

test('what came to lie over a button as it was pressed is the reason given', async () => {
  // (The driver says so further down in its error, not in the first line.)
  const more = `<script>document.querySelector('button').addEventListener('pointermove', () => { const over = document.createElement('div'); over.style = 'position: fixed; inset: 0'; document.body.append(over); });</script>`;
  const { result, site } = await signIn(more, [FORM], { maxSteps: 1 });
  assert.deepEqual([result.done, site.submitted], [false, []]);
  assert.match(result.inTheWay!, /^Something on the page lies over/);
});

test('an honest form is sent, and the routes of the program go on working', async () => {
  const own: string[] = [];
  const { result, site } = await signIn('', [FORM, DONE], {}, async (page) => {
    // On the page itself, which is asked before any of the context's.
    await page.route('**/*', async (route) => {
      own.push(new URL(route.request().url()).pathname);
      await route.continue();
    });
  });
  assert.deepEqual([result.done, site.submitted, result.notes, result.inTheWay], [true, [SENT], [], undefined]);
  assert.ok(own.filter((asked) => asked === '/signin').length === 2, own.join());
});

test('windows and frames of the page are held too, and other pages of the program are not', async () => {
  const site = await startSite(`<iframe name="inside" src="/done"></iframe>`);
  const context = await chrome.newContext();
  const refused = ({ url }: { url: string }) => (url.startsWith(other) ? 'not there' : undefined);
  const send = (page: Page, target: string) =>
    page.evaluate(([to, target]) => {
      const form = document.createElement('form');
      Object.assign(form, { action: `${to}/${target}`, method: 'post', target });
      document.body.append(form);
      form.submit();
    }, [other, target] as const);
  try {
    const [mine, others] = [await context.newPage(), await context.newPage()];
    for (const page of [mine, others]) await page.goto(`${site.url}/signin`);
    reached.length = 0;
    const letGo = await new PlaywrightBrowser(mine).guard(refused);
    for (const target of ['_self', '_blank', 'inside']) await send(mine, target);
    await mine.waitForTimeout(500);
    assert.deepEqual(reached, []);
    await send(others, '_self');
    await others.waitForTimeout(500);
    assert.deepEqual(reached, ['POST /_self']);
    await letGo();
    await send(mine, 'inside');
    await mine.waitForTimeout(500);
    assert.deepEqual(reached, ['POST /_self', 'POST /inside']);
  } finally {
    await context.close();
    await site.close();
  }
});

/** Have `route` of a place fail from its `from`th time on, as Playwright's does: what was to be
 * put there is there all the same. The hooks that are left on it at any moment. */
function failingRoutes(place: Page | BrowserContext, from: number, before: () => Promise<void> = async () => undefined): Set<unknown> {
  const left = new Set<unknown>();
  const [route, unroute] = [place.route.bind(place), place.unroute.bind(place)] as [Page['route'], Page['unroute']];
  let times = 0;
  Object.assign(place, {
    route: async (...given: Parameters<Page['route']>) => {
      await before();
      left.add(given[1]);
      if (!(place as Page).isClosed?.()) await route(...given);
      if (++times >= from) throw new Error(`no route: ${PASSWORD}`);
    },
    unroute: async (...given: Parameters<Page['unroute']>) => {
      left.delete(given[1]);
      await unroute(...given);
    },
  });
  return left;
}

test('a task whose hold cannot be put on, or not be kept on, ends before anything more is typed', async () => {
  // At first (the context's is there, the page's is not), and before the second of two fields.
  for (const [where, from, typed] of [['page', 1, ''], ['page', 3, SENT.email], ['context', 3, SENT.email]] as const) {
    const site = await startSite();
    const context = await chrome.newContext();
    const page = await context.newPage();
    const left = [failingRoutes(context, where === 'context' ? from : Infinity), failingRoutes(page, where === 'page' ? from : Infinity)];
    const service = new FakeService(PARAMS, undefined, FORMS);
    const store = new MemoryStore();
    await answering(service, store, [FORM, FORM], PARAMS);
    const client = new BlindAPI({ baseUrl: service.base, token: 'a-test-token-c41f9e0b72', store, fetch: service.fetch });
    try {
      await page.goto(`${site.url}/signin`);
      const ended = await client.scribe.run(new PlaywrightBrowser(page), FORM.task, VAULT, { wholePage: true }).then(
        () => assert.fail('the task went on'),
        (failure: Error) => failure,
      );
      assert.ok(ended instanceof NotGuardedError && !(ended instanceof BrowserError) && !allOf(ended).includes(PASSWORD), `${where} ${from}: ${ended}`);
      assert.equal(service.pages, typed ? 1 : 0);
      assert.deepEqual([await page.inputValue('#f-email'), await page.inputValue('#f-password'), site.submitted], [typed, '', []]);
      // Nothing of the hold is left, on either.
      assert.deepEqual(left.map((hooks) => hooks.size), [0, 0], `${where} ${from}`);
      reached.length = 0;
      await page.goto(`${other}/after?p=${encodeURIComponent(SENT.email)}`);
      assert.equal(reached.length, 1);
    } finally {
      await context.close();
      await site.close();
    }
  }
});

test('a window that cannot be held ends the task while it is open, and not once it is closed', async () => {
  const site = await startSite();
  try {
    for (const closed of [false, true]) {
      const context = await chrome.newContext();
      const page = await context.newPage();
      await page.goto(`${site.url}/signin`);
      const browser = new PlaywrightBrowser(page);
      const letGo = await browser.guard(() => undefined);
      const opening = page.waitForEvent('popup');
      await page.evaluate(() => void window.open('about:blank'));
      const popup = await opening;
      const left = failingRoutes(popup, 1, async () => void (closed && (await popup.close())));
      const target = /textbox "Email address"[^\n]*\[ref=(\w+)\]/.exec(await browser.snapshot())![1]!;
      await browser.probe(target, '(el) => ({})');
      const call = browser.call('browser_type', { target, text: 'maya' });
      if (closed) await call;
      else await assert.rejects(call, (failure: Error) => failure instanceof NotGuardedError && !failure.message.includes(PASSWORD));
      assert.equal(await page.inputValue('#f-email'), closed ? 'maya' : '');
      await letGo();
      assert.equal(left.size, 0);
      await context.close();
    }
  } finally {
    await site.close();
  }
});

test("a route of the program's that answers everything does not go before the hold", async () => {
  const site = await startSite();
  const page = await (await chrome.newContext()).newPage();
  const mine = (page: Page) => page.route('**/*', (route) => route.continue());
  try {
    for (const when of ['before', 'inside']) {
      await page.goto(`${site.url}/signin`);
      const browser = new PlaywrightBrowser(page);
      if (when === 'before') await mine(page);
      const letGo = await browser.guard(({ url }) => (url.startsWith(other) ? 'not there' : undefined));
      if (when === 'inside') await mine(page);
      reached.length = 0;
      const button = /button "Sign in"[^\n]*\[ref=(\w+)\]/;
      for (const target of ['_self', '_blank']) {
        await page.evaluate(([to, target]) => Object.assign(document.querySelector('form')!, { action: `${to}/${target}`, target }), [other, target] as const);
        const pressed = button.exec(await browser.snapshot())![1]!;
        await browser.probe(pressed, '(el) => ({})');
        await browser.call('browser_click', { target: pressed });
      }
      assert.deepEqual(reached, [], when);
      await letGo();
      await page.unrouteAll();
    }
  } finally {
    await page.context().close();
    await site.close();
  }
});
