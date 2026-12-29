// The stretches of code the documentation shows, as functions the tests run.
//
// `test/end-to-end.test.ts` runs every one of them against the local stack, with the
// service's address and the made-up site's swapped for the local ones.

import { BlindAPI, BrowserError, Vault, describeProgress } from 'blindapi';
import type { Embedding, EntityType, Found, Look, ScribeResult, ScribeTask, SignInOffer, Step } from 'blindapi';
import { PlaywrightBrowser } from 'blindapi/playwright';
import type { Page } from 'playwright-core';

export async function signIn(): Promise<BlindAPI> {
  const client = new BlindAPI({ baseUrl: 'https://api.example' });
  // The service gives an address and a code, which this shows. Open the address in a
  // browser, sign in there and allow the sign-in. No password is typed here.
  const signed = await client.signIn();
  console.log('signed in as', signed.account);
  return client;
}

export function apiKey(): BlindAPI {
  // A key made in the app signs a program's calls. Keep it out of the code, like a password.
  const client = new BlindAPI({ baseUrl: 'https://api.example', apiKey: process.env.BLINDAPI_API_KEY });
  return client;
}

export async function signInShown(show: (offer: SignInOffer) => void): Promise<BlindAPI> {
  const client = new BlindAPI({ baseUrl: 'https://api.example' });
  // A program with its own way of showing the address and the code is given them.
  await client.signIn({ onOffer: show });
  return client;
}

export function logs(): BlindAPI {
  // Every stage as a line of the log, in place of what a terminal shows.
  const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console });
  return client;
}

export function fewerLogs(): BlindAPI {
  // Only what the library went on from by itself; 'debug' adds every request instead.
  const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console, logLevel: 'warn' });
  return client;
}

export function ownProgress(): BlindAPI {
  // A program that shows progress its own way hears each stage.
  const client = new BlindAPI({
    baseUrl: 'https://api.example',
    onSetUp: (progress) => console.log(describeProgress(progress)),
    onSession: (session) => console.log(session.describe()),
  });
  return client;
}

export async function setUp(): Promise<BlindAPI> {
  // This device keeps its secret key in ~/.blindapi. The key never leaves it.
  const client = new BlindAPI({ baseUrl: 'https://api.example' });
  // Once per device, and safe to run again: it carries on where it stopped.
  await client.device.setUp({ models: ['scribe'] });
  return client;
}

export function savedDetails(password: string): Vault {
  // The details a task may type.
  const vault = new Vault(
    {
      'name.full': 'Maya Okafor',
      email: 'maya.okafor@example.com',
      'login.parcelly.email': 'maya.okafor@example.com',
      'login.parcelly.password': password,
    },
    // A saved login is typed on its own site and nowhere else.
    { sites: { parcelly: ['parcelly.example'] } },
  );
  return vault;
}

export async function start(client: BlindAPI, vault: Vault): Promise<ScribeTask> {
  // A session is a machine that is ready for your requests. It closes by itself when idle.
  const session = await client.scribe.session();
  const task = client.scribe.task('Sign in to my Parcelly account.', vault, { session });
  return task;
}

export async function fill(task: ScribeTask, page: Page): Promise<ScribeResult> {
  // Runs the task on a Playwright page until it stops.
  const result = await task.run(new PlaywrightBrowser(page));
  console.log(result.stop.reason);
  return result;
}

export async function loop(task: ScribeTask, page: Page): Promise<Step> {
  const browser = new PlaywrightBrowser(page);
  const look: Look = (target, script) => browser.probe(target, script);
  let step: Step;
  // A form that would take what was typed where it may not go is stopped as it leaves.
  const letGo = await task.guard(browser);
  try {
    for (;;) {
      // The page is encrypted here before it is sent, and the reply is opened here.
      // Each control is looked at in the live page before anything is typed into it.
      step = await task.step(await browser.snapshot(), { look });
      if (step.kind === 'stop') break;
      const failed: string[] = [];
      for (const call of step.calls) {
        // The button that sends the form is looked at once more, just before it is pressed.
        if (call.lookAgain && (await task.pressRefused(call, look))) continue;
        try {
          await browser.call(call.tool, call.arguments);
        } catch (error) {
          if (!(error instanceof BrowserError)) throw error;
          failed.push(`${call.action}: ${error.message}`);
        }
      }
      await task.browserErrors(failed);
    }
  } finally {
    await letGo();
  }
  return step;
}

export function describe(step: Step): void {
  if (step.kind === 'act') {
    // Calls to make in the browser. Each one was checked on this device first.
    for (const call of step.calls) console.log(call.tool, call.action);
    // What the device refused to do, and why.
    for (const refused of step.heldBack) console.log('held back:', refused.action, '-', refused.why);
  } else {
    // The task is over: "done" when the model says it is complete.
    console.log(step.reason);
  }
}

export function ownTransport(): BlindAPI {
  // Sends one request and returns the answer, whatever its status.
  const send: typeof fetch = (input, init) => fetch(input, init);
  const client = new BlindAPI({ baseUrl: 'https://api.example', fetch: send });
  return client;
}

export async function textSetUp(): Promise<BlindAPI> {
  const client = new BlindAPI({ baseUrl: 'https://api.example' });
  // The keys for reading text are made here and sent once.
  await client.device.setUp({ models: ['tacet'] });
  return client;
}

export async function find(client: BlindAPI, text: string): Promise<Found> {
  // The text is encrypted here before it is sent, and the replies are opened here.
  const found = await client.tacet.find(text, {
    onProgress: (progress) => console.log(`${progress.answered}/${progress.parts}`),
  });
  for (const span of found.spans) console.log(span.label, text.slice(span.start, span.end));
  return found;
}

export function redact(found: Found): string {
  // Check that the whole text was read before trusting what was found in it.
  if (!found.complete) {
    for (const stretch of found.unchecked) console.log('not checked:', stretch.start, stretch.end);
  }
  // Every finding is replaced by its kind, and anything unread by [unchecked].
  console.log(found.redacted);
  return found.redacted;
}

export async function entitiesSetUp(): Promise<BlindAPI> {
  const client = new BlindAPI({ baseUrl: 'https://api.example' });
  // Heron reads text as Tacet does, and uses the same keys.
  await client.device.setUp({ models: ['heron'] });
  return client;
}

export async function entities(client: BlindAPI, text: string): Promise<Found<EntityType>> {
  // The text is encrypted here before it is sent, and the replies are opened here.
  const found = await client.heron.find(text);
  // Each span is an entity; its label is an EntityType, one of ENTITY_TYPES.
  for (const entity of found.spans) console.log(entity.label, text.slice(entity.start, entity.end));
  // A stretch that could not be read may hold entities: it is listed, never left out.
  for (const stretch of found.unchecked) console.log('not checked:', stretch.start, stretch.end);
  return found;
}

export async function findFast(client: BlindAPI, text: string): Promise<Found> {
  // The fast one of the two models for this job, with the same calls. A session is with one
  // model: end the open one before turning to another.
  const found = await client.tacet.fast.find(text);
  console.log(found.redacted);
  return found;
}

export async function embed(client: BlindAPI, text: string): Promise<Embedding | undefined> {
  // The text is encrypted here before it is sent, and the reply is opened here.
  const embedding = await client.amber.embed(text);
  // undefined: the reply could not be used. Asking again gives the same answer.
  // The numbers say about as much as the text: keep them where you would keep the text.
  console.log(embedding ? `${embedding.vector.length} numbers` : 'no embedding');
  return embedding;
}
