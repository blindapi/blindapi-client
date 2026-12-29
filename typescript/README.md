# blindapi

The TypeScript client for [BlindAPI](https://blindapi.ai): models that run in the cloud on data only your device can read. Your device makes the keys, encrypts every page and text before it is sent, and opens every reply. The service computes on what it cannot see.

- **Scribe** is a browser agent that fills in forms and sends them. The cloud never sees the page or the details it types.
- **Tacet** finds personal and health information in a text. The cloud never sees the text.
- **Heron** finds the named entities in a text: people, organizations, places and more. The cloud never sees the text.
- **Cascade** sorts a text into labels of your own. The cloud never sees the text, and your labels stay on your device.
- **Amber** turns a text into a vector, for searching and comparing texts by meaning. The cloud never sees the text.

Make an account at [app.blindapi.ai](https://app.blindapi.ai/register) with your Google account, and add funds there: requests are paid from the account's balance. Then sign this device in (below), or make an API key in the app for a program that runs by itself.

The package runs in Node and in a browser, from the same import.

## Install

This is a pre-release, so name its tag. Playwright is for filling in forms in a browser; the models that read text do not need it.

```sh
npm install blindapi@alpha playwright
npx playwright install chromium
```

## Sign in

A device signs in from a browser. The client shows an address and a short code; you open the address on this computer or any other, sign in to your account there, check that the page shows the same code, and allow the sign-in. No password is typed into your program or your terminal.

```ts
const client = new BlindAPI({ baseUrl: 'https://api.example' });
// The service gives an address and a code, which this shows. Open the address in a
// browser, sign in there and allow the sign-in. No password is typed here.
const signed = await client.signIn();
console.log('signed in as', signed.account);
```

In Node the address and the code are written on standard error, whether or not the client has a logger, and are never in the log. A program with its own way of showing them, and every page in a browser, passes `onOffer`, which is given `offer.addressWithCode` (or `offer.address`) and `offer.code`. The sign-in is kept in the client's store (`~/.blindapi` in Node), so the next `new BlindAPI()` finds this device signed in; `await client.isSignedIn()` says whether it is, and `client.signOut()` ends it.

### A program that runs by itself

A server, a scheduled job or CI signs with an API key that you make in the app at https://app.blindapi.ai, in place of a sign-in. Set `BLINDAPI_API_KEY` in its environment, or pass the key:

```ts
// A key made in the app signs a program's calls. Keep it out of the code, like a password.
const client = new BlindAPI({ baseUrl: 'https://api.example', apiKey: process.env.BLINDAPI_API_KEY });
```

What the program passes comes first, then `BLINDAPI_API_KEY`, then `BLINDAPI_TOKEN`; passing both `apiKey` and `token` is an error. The key is never logged or shown. A key the service no longer takes throws `ApiKeyError`, which says whether it was revoked, has run out or isn't known, and where to make a new one. `client.signOut()` doesn't end a key, since other programs may use it: revoke it in the app. A page in a browser takes no API key, since anybody who opens the page could read it; it signs in.

The device's secret key lives in its folder, `BLINDAPI_HOME`. On a machine that starts anew each time, such as a container, give that folder a volume that stays. Otherwise every start makes and sends all of the device's keys again, which takes minutes, and counts as another machine of the account's (below). With Docker, for example:

```sh
docker run -e BLINDAPI_API_KEY -e BLINDAPI_HOME=/data/blindapi -v blindapi:/data/blindapi your-image
```

One API key may serve several machines, each with a folder of its own: each keeps its own keys beside the others', up to five machines for each kind of model. Past that, the one unused longest makes room, but never one used in the last day: then a sixth is refused (a `RefusedError` with the code `too_many_machines`) until one has been idle for a day. Machines that share one store (below) are one device and count once. Set a new folder or store up once for each kind of model you use before several programs start on it, so that they don't each send keys of their own. A folder or a store belongs to one credential at a time: sign every program that shares it with the same API key, or with the same sign-in. Signing in again on a folder (`client.signIn()` or `blindapi sign-in`) ends the sign-in it had, and the device goes on with its keys; one that goes from a sign-in to an API key, or back, makes and sends new keys. To replace an API key, revoke the old one in the app before you use the new one.

### A store of your own

On a platform whose disk is wiped at every restart, such as Heroku, a folder loses the device's secret key, and every start makes and sends all of its keys again and counts as another machine: a sixth start within a day is refused (`too_many_machines`). Give the client a store of your own instead, a database, Redis or a bucket, and the device keeps its secret key, its counts and everything else there:

```ts
// Everything goes into the store sealed with BLINDAPI_STORE_KEY; the API key signs the calls.
const client = new BlindAPI({ baseUrl: 'https://api.example', store: new PostgresStore(db) });
```

A store is any object with four methods, each a promise: `get(name)`, `put(name, value)`, `remove(name)` and `compareAndSet(name, expected, value)`. The last keeps `value` only if what is there is `expected` byte for byte (`undefined` for nothing), in one step that no other write comes between, and says whether it did. The library counts what it sends under a key through it, so that two programs on one store never count short; a store without it is refused. Two more promises the library can't check, and depends on: `get` sees every write that has completed, from any program, so never a replica or a cache that lags behind (DynamoDB only with consistent reads, Redis only from its primary); and `compareAndSet` is one step for each name. It has to hold values of up to 100 MB, which rules out stores with small limits on one value. For Postgres, with `db` a `pg` Pool (or Client):

```ts
import { BlindAPI } from 'blindapi';
import type { OwnStore } from 'blindapi';

/** What is used of a `pg` Pool or Client. */
interface Postgres {
  query(text: string, values: unknown[]): Promise<{ rows: { value: Uint8Array }[]; rowCount: number | null }>;
}

export class PostgresStore implements OwnStore {
  // One table: CREATE TABLE blindapi (name text PRIMARY KEY, value bytea NOT NULL).
  readonly db: Postgres;

  constructor(db: Postgres) {
    this.db = db;
  }

  async get(name: string): Promise<Uint8Array | undefined> {
    const { rows } = await this.db.query('SELECT value FROM blindapi WHERE name = $1', [name]);
    return rows[0]?.value;
  }

  async put(name: string, value: Uint8Array): Promise<void> {
    await this.db.query('INSERT INTO blindapi (name, value) VALUES ($1, $2) ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value', [name, value]);
  }

  async remove(name: string): Promise<void> {
    await this.db.query('DELETE FROM blindapi WHERE name = $1', [name]);
  }

  async compareAndSet(name: string, expected: Uint8Array | undefined, value: Uint8Array): Promise<boolean> {
    // One statement each way, so no other write comes between the comparison and the write.
    const done =
      expected === undefined
        ? await this.db.query('INSERT INTO blindapi (name, value) VALUES ($1, $2) ON CONFLICT DO NOTHING', [name, value])
        : await this.db.query('UPDATE blindapi SET value = $1 WHERE name = $2 AND value = $3', [value, name, expected]);
    return done.rowCount === 1;
  }
}
```

`examples/own-store.ts` has the same for Redis (a Lua script that compares and writes in one step) and for S3 (conditional writes with `IfNoneMatch` and `IfMatch`).

Everything the library puts in the store is sealed first, with `BLINDAPI_STORE_KEY` (or the `storeKey` option): 32 random bytes in hexadecimal (`node -e "console.log(crypto.randomBytes(32).toString('hex'))"`), kept where your other secrets are and never in the store. Each thing is bound to its name. Whoever runs the store can't read anything in it, the secret key included, and can't move a thing under another name. Whoever has both the store's contents and `BLINDAPI_STORE_KEY` can read all of it. What a store's operator can still do is give back an older value it once held, or delete one. A count set back or deleted would let a key be used past its limit. The library takes a key whose count is gone, however much of it is gone, as used up and makes a new one. What it can't tell apart is a count put back to an older value, or the whole store put back to an earlier state at once: then the key goes on from the older numbers. Use a store you trust not to be rolled back or emptied, even if you don't trust it to be read. Where one storage holds several devices under names or prefixes of your own, give each its own `BLINDAPI_STORE_KEY`: the seal binds a thing's name, not the device, so one device's things could otherwise be copied over another's. Several machines that share one store are one device, with one secret key and one count, and don't take each other's keys away. A client on a store of your own keeps no sign-in there: give it an API key or a token. A page in a browser keeps its things in the browser's own storage, as [In a browser](#in-a-browser) says.

## Your first request

```ts
import { text as readAll } from 'node:stream/consumers';

import { BlindAPI } from 'blindapi';

// Read private text from a file or from standard input.
const text = await readAll(process.stdin);

// `progress: true`: a terminal shows how far each call is.
const client = new BlindAPI({ baseUrl: 'https://api.example', progress: true });
// Once per device: this shows an address and a code to allow in a browser.
if (!(await client.isSignedIn())) await client.signIn();
// The first request sets this device up, and takes a while.
// The text is encrypted on this device before it is sent, and the replies are opened here.
const found = await client.tacet.find(text);
// Done: end the session. An open session keeps a machine running.
await client.close();
```

**At a terminal you can see how far it is.** With `new BlindAPI({ ..., progress: true })`, or `BLINDAPI_PROGRESS=1` where standard error is a terminal, a Node program shows each step with its time on standard error while a call runs, and takes that away before the call returns. The first request says that it sets this device up, and a session says when a machine is being started for it. Without that the client writes nothing by itself apart from a sign-in's address and code; `progress: false` keeps it silent even where the variable is set.

**For a program that runs by itself there is the log.** The client logs nothing until you give it a logger. Any with `debug`, `info`, `warn` and `error` methods fits:

```ts
// Every stage as a line of the log, in place of what a terminal shows.
const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console });
```

`logLevel: 'debug'` adds every request with its status and time, and `logLevel: 'warn'` keeps only what the library went on from by itself:

```ts
// Only what the library went on from by itself; 'debug' adds every request instead.
const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console, logLevel: 'warn' });
```

Every line begins with the name of its kind (`blindapi.setup`, `blindapi.session`, `blindapi.request`, `blindapi.http`). A program's clients share one logger: the one given last. No level logs your keys, your token, the text you send or anything that comes back.

**End your session when you are done.** A request opens a session, and an open session keeps a machine running for you until it has been idle for some minutes. `await client.close()` ends the one your client opened, and `client.sessions.end()` ends this device's open session, the one `client.sessions.current()` finds. `client.sessions.follow(session)` and `client.sessions.end(session)` take only a session of this device's: another device's is refused (`RefusedError`, `keys_not_ours`), and nothing of it is ended. If a Node program has nothing left to do while this device's keys are still being sent, its session ends first. With `progress: true` the program stays until they are there and shows how far they are, and Ctrl-C ends that wait at once; without it, the program doesn't wait, unless it waits for them itself (`await client.device.rest`, `setUp({ rest: 'wait' })` or `sendRest()`). Either way what has arrived stays, and the next run carries on where it stopped. A program that is ended with `process.exit()`, as Node's own prompt is by `.exit`, can't wait: at a terminal, or in the log, a line then says that the keys weren't all there yet, and the next run carries on. Each device has a session of its own, and an account as many at once as the service allows: past that a request is refused (`too_many_sessions`) until another device's session has ended, by itself after some idle minutes or with `client.close()` there. Signing in again on the same folder, or in the same site's storage, is still the same device; any other new sign-in is a device of its own.

Nothing has to be set up by hand. The first request to a model sets this device up for it: the device makes its secret key, keeps it in its store, and sends the service the keys it computes with. That first request takes a while; requests after it take seconds. If you don't use this device for a long time, the service deletes its keys. The next request then says so, makes new ones and sends them by itself. A session can take a while to be ready too, and its first line says what the wait is. A program that shows progress its own way is told the same things through two callbacks (`describeProgress(progress)` and `session.describe()` are the lines; `session.coldStart` is the wait's explanation if you follow a session yourself):

```ts
// A program that shows progress its own way hears each stage.
const client = new BlindAPI({
  baseUrl: 'https://api.example',
  onSetUp: (progress) => console.log(describeProgress(progress)),
  onSession: (session) => console.log(session.describe()),
});
```

The secret key never leaves this device. A device has one for each kind of work (filling in forms, reading texts), made the first time you use a model of that kind; models that do the same kind of work share it. A key is used for a limited number of requests, and the client makes the next one by itself, in the background, well before they run out; the log says so. Where the service takes a device's keys in two uploads, `setUp` resolves after the smaller first one and the device is ready; the rest follows by itself while you work (`client.device.rest` is that upload, `client.device.keys()` says what the service holds). In a browser the device keeps its things in the site's own storage instead of a folder, with the secret key sealed there; [In a browser](#in-a-browser) says how to host it.

You can also set a device up ahead of time:

```ts
// This device keeps its secret key in ~/.blindapi. The key never leaves it.
const client = new BlindAPI({ baseUrl: 'https://api.example' });
// Once per device, and safe to run again: it carries on where it stopped.
await client.device.setUp({ models: ['scribe'] });
```

## Fill in a form

A task is one thing you want done, in your own words. The service answers with the name of a saved detail, your device looks it up and types it, and a saved login is only ever typed on its own site.

```ts
import { BlindAPI, Vault } from 'blindapi';
import { PlaywrightBrowser } from 'blindapi/playwright';
import { chromium } from 'playwright';

// This device is signed in already: client.signIn(), or the blindapi command's sign-in.
const client = new BlindAPI({ baseUrl: 'https://api.example' });
const vault = new Vault(
  {
    'login.parcelly.email': 'maya.okafor@example.com',
    'login.parcelly.password': process.env.PARCELLY_PASSWORD!,
  },
  { sites: { parcelly: ['parcelly.example'] } },
);

const browser = await chromium.launch();
const page = await browser.newPage();
await page.goto('https://parcelly.example/signin');
const result = await client.scribe.run(new PlaywrightBrowser(page), 'Sign in to my Parcelly account.', vault);
await browser.close();

console.log(result.stop.reason);
for (const refused of result.heldBack) console.log('held back:', refused.action, '-', refused.why);
```

Everything Scribe proposes is checked on your device before it touches the page. What the checks refuse is in `result.heldBack`, with the reason, and is never typed.

A payment card is used only where your program allows it: `{ allow: ['card'] }`. The wording of a task never gives that leave by itself.

The page is read before a session is asked for, so a page that is closed fails at once and starts no machine. If the browser was closed, launch a new one and open the page in it.

### What the checks hold, and what they don't

Scribe checks where a form goes before it presses a button, once with the rest of the page and again just before the press. While a task runs on Playwright, it also looks at each form and link as it leaves the browser, in the page, in its frames and in the windows it opens, and stops one that would take something it typed to where it may not go. A saved login goes only to the site it was saved for. A card's number and its security code go only to the site they were typed on, or where that page's form or button sends them. Nothing typed goes over plain http, except to your own computer, and no password, card number or code is put into an address. Anything else, such as an email address, may go to any https site. Scribe tells a site by its address, so a page that a site serves for somebody else under its own address counts as that site's. Nothing is typed into a frame of another site than the page's, on Playwright or with another driver that says which frames a control is in. Where that check can't be set up or kept, the task ends with a `NotGuardedError` before anything more is typed. There are requests it doesn't see. If a site's answer sends the form on to another address, the browser goes there. A service worker of the site answers and sends requests by itself; `serviceWorkers: 'block'` when you make the Playwright context turns those off. A route your program adds while a task runs is asked before Scribe's check until the next thing Scribe does on the page. And it doesn't look at what a page sends after the task is over.

A page's own script can do what it likes with a value as soon as it is typed. In a loop of your own that leaves out `task.guard`, or with a browser driver that has no `guard`, only the check before the press holds; a form that names no method and has no script to send it can then put what is in it, a password too, into the address of its own site. So give a task details only for sites you trust with them.

To fill a form and not send it, pass `submit: false`. No button is pressed then, whatever the task says, and the run ends with `not_sent`. A task can say it too ("fill it in, but don't submit it"), but Scribe doesn't understand every way to put it. The option is the sure one.

The checks look at whose details a field asks for, too. The vault is one person's. Where two parts of a page ask for the same kind of detail, or one part says that it is the person's, a detail goes only into a part whose title is plainly that person's, such as "Your details", "Patient" or "Shipping address". A part with any other title stays empty, and so does one that names somebody else or a company. A page with one part is filled under almost any title, with one exception: a field or a part for an address, a name or a number of another time or place ("Previous address", "New address", "Name at birth", "Backup phone") stays empty everywhere, because only you know which one the vault has. Each detail goes into one field only where a part of a form has several for it ("Phone" and "Work phone", "Player 1 name" and "Player 2 name"), the plain one or the first. A birth date goes in only where the field or its title speaks of birth. A field whose label names a condition ("Email to use if you lose access") stays empty. The titles are the headings, legends and bold lines of the page, and the words are read in English, from fixed lists. Look the form over before it's sent, above all a part for a second address, such as a mailing or billing address: with `submit: false`, Scribe leaves it filled in and unsent for that.

A kind of detail that the task rules out ("don't use my phone number") isn't typed, even where `allow` names it, and a sentence that can be read both ways counts as a no. A box is ticked for the usual agreement to a site's terms, for the sentence that what stands in the form is true, or where the task names it. Other boxes are left to you.

On a form in several parts, a part whose title doesn't clearly say that it's the person's can stay empty. The form is still sent without it, unless you pass `submit: false` or the site refuses. `result.heldBack` lists what Scribe wanted to do and the checks refused, with the reason. It doesn't list a field or a box that Scribe passed over by itself.

`result.notes` says why Scribe stopped a form or link. Where something lies over what Scribe was to press, `result.inTheWay` says so.

### Step by step

`run` is a loop you can write yourself, with Playwright or with any other browser driver. Another driver is an object with the calls of `Browser`. For each control it says which frames the control is in, as the driver knows it and not as the page says (`Looked`); without that, no login and no card is typed. It writes a text into the very element that was looked at and never through the page's keyboard, which types to whatever has the focus.

```ts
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
```

A step gives back the calls to make, or says the task is over:

```ts
if (step.kind === 'act') {
  // Calls to make in the browser. Each one was checked on this device first.
  for (const call of step.calls) console.log(call.tool, call.action);
  // What the device refused to do, and why.
  for (const refused of step.heldBack) console.log('held back:', refused.action, '-', refused.why);
} else {
  // The task is over: "done" when the model says it is complete.
  console.log(step.reason);
}
```

## Find personal information in a text

```ts
// The text is encrypted here before it is sent, and the replies are opened here.
const found = await client.tacet.find(text, {
  onProgress: (progress) => console.log(`${progress.answered}/${progress.parts}`),
});
for (const span of found.spans) console.log(span.label, text.slice(span.start, span.end));
```

A result always says whether the whole text was read. A stretch that could not be read is listed in `found.unchecked` and marked in the redacted text, and is never passed off as free of personal information.

```ts
// Check that the whole text was read before trusting what was found in it.
if (!found.complete) {
  for (const stretch of found.unchecked) console.log('not checked:', stretch.start, stretch.end);
}
// Every finding is replaced by its kind, and anything unread by [unchecked].
console.log(found.redacted);
```

`found.clean` is true only when the whole text was read and nothing was found in it.

A text whose reply could not be used keeps the answer it got: ask again and you get the same one, and nothing is sent. The text goes again by itself after this device's key has been changed. That holds for every model that takes a text. If you decide that one text is worth sending again now, `findAgainByHand` (for labels, `classifyAgainByHand`) does it. It is for a person, one text at a time, and not for a program that runs by itself, because the service can tell from it that its earlier reply could not be used.

## Find the entities in a text

```ts
// The text is encrypted here before it is sent, and the replies are opened here.
const found = await client.heron.find(text);
// Each span is an entity; its label is an EntityType, one of ENTITY_TYPES.
for (const entity of found.spans) console.log(entity.label, text.slice(entity.start, entity.end));
// A stretch that could not be read may hold entities: it is listed, never left out.
for (const stretch of found.unchecked) console.log('not checked:', stretch.start, stretch.end);
```

An entity is a `person`, an `organization`, a `location`, a `building`, an `event`, a `product`, a work of `art`, or an `other` named thing. The result is the `Found` that Tacet returns, with the same promise: `found.complete` says whether the whole text was read, and a stretch that was not is never passed off as holding no entity.

## Sort a text into your own labels

Teach Cascade your labels once: a sentence that describes each one and, if you have them, a few examples. They are kept on this device under the name you give them.

```ts
const taught = await client.cascade.teach('support', [
  {
    label: 'billing',
    description: 'Questions about invoices, charges, refunds and payment methods.',
    examples: ['I was charged twice for my subscription this month.'],
  },
  {
    label: 'shipping',
    description: 'Questions about delivery times, tracking numbers and lost parcels.',
    examples: ['My parcel has been stuck in transit for a week.'],
  },
  {
    label: 'account',
    description: 'Questions about signing in, passwords and profile settings.',
    examples: ['I forgot my password and the reset email never arrives.'],
  },
]);
// The labels are kept on this device as "support". Check that they were.
if (!taught.kept) console.error('the labels could not be taught this time');
```

Then sort any text into them.

```ts
// Then sort any text. It is encrypted here before it is sent, and the reply is opened here.
const sorted = await client.cascade.classify('support', 'Why is there an extra charge on my card?', { most: 3 });
```

What comes back is a label in your own words and, when you ask for more than one, the next labels in order, three at the most. No score, confidence or embedding is returned.

## The fast models

Tacet, Heron and Cascade each come as two models: the accurate one, and a fast one beside it with the same calls.

```ts
// The fast one of the two models for this job, with the same calls. A session is with one
// model: end the open one before turning to another.
const found = await client.tacet.fast.find(text);
console.log(found.redacted);
```

`client.heron.fast` and `client.cascade.fast` are the other two. Tacet, Heron, Cascade and their fast ones share this device's keys, so turning to one needs no new key upload. The first use of each model still downloads its files. The two Cascades read a text differently, so teach your labels to the one you sort with.

## Your own `fetch`

```ts
// Sends one request and returns the answer, whatever its status.
const send: typeof fetch = (input, init) => fetch(input, init);
const client = new BlindAPI({ baseUrl: 'https://api.example', fetch: send });
```

## What stays on your device

- The secret key. It is made on your device, kept where only you can read it, and is in no request, no error message and no log.
- The pages you visit and the texts you check, except encrypted under your key.
- Every decrypted reply, and whether a reply could be used at all.

Your saved details are used here: the service answers with the name of one, and your device looks it up and types it into the site you're on. What a site itself shows on its page is part of the page.

Several programs on one computer may use the same folder at once, Node programs, the `blindapi` command and the Python package together: the device keeps count of what each key has sent, and the count is changed under a lock, so every program's requests are counted. Tabs of one origin in a browser count the same way, in one transaction of the storage. Keep a folder on one computer.

## Room on the disk

Before a model's files are downloaded or keys are made, the client looks at how much is free where it keeps its things. If that is too little, it stops there and says how much it needs. In a browser it goes by the browser's own estimate for your site. The keys that are uploaded are never on your disk.

## In a browser

In a page, either give the client a `token` or let the user sign in, not both on one site. Going back and forth between the two in the same storage makes and sends new keys each time. Each time counts towards the three in 30 days that the client does by itself, and each set of keys stays as one of the account's machines. When the user signs in again, another open tab of the site gets a `NotSignedInError` until it is loaded again.

In a browser the secret key is kept in the site's own storage (IndexedDB), sealed under a key that the browser makes for that storage and will not export. What is stored is the sealed form only; a key left by a version from before this was so is sealed when it is next read.

The keys are made by web workers, so the page goes on answering while they are. The workers run one script of this package, served with your own files: a bundler that follows `new URL('./file.js', import.meta.url)`, as Vite and webpack do, includes it by itself. Where a page may start no worker, the keys are made in the page, which does not answer until each piece of them is done.

A browser shares one origin's storage with every script that runs on that origin. So give the client an origin of its own:

- Serve the page that creates the client from a dedicated origin, such as `keys.your-site.example`, with nothing else on it: no analytics, no tag manager, no third-party widgets, no content that users write.
- Embed that page in your site as an `<iframe>` and talk to it with `postMessage`. Your site sends it the page to fill in or the text to check and gets back what to do or what was found; the key, the saved details and every decrypted reply stay inside the frame. In the frame, answer only messages whose `event.origin` is your site's.
- Send that origin a strict `Content-Security-Policy` (`script-src 'self' 'wasm-unsafe-eval'`, which lets the page run this package's WebAssembly and no other code from a string, and `connect-src` limited to your own files, the service and its storage), so that only your own script can ever run there.
- Serve it over https. A browser seals keys only for a page that is served over https (or from the machine itself during development).

```html
<iframe src="https://keys.your-site.example/" sandbox="allow-scripts allow-same-origin"></iframe>
```

With that in place the key is another origin's: a script on your main site, whatever it is, cannot read it, and can only ask the frame for what the frame offers.

## Errors

Every error of the service or of a request is a `BlindAPIError`; a wrong argument, or a package file that can't be loaded, throws an ordinary `Error`. What the browser could not do is a `BrowserError`, and a check on what leaves it that can't be set up or kept is a `NotGuardedError`; neither is a `BlindAPIError`. `RefusedError` carries the service's `code`, which is what a program reads; `ApiKeyError`, a kind of `NotSignedInError`, means the service no longer takes the API key and says where to make a new one; `NotSignedInError`, `NotSetUpError`, `UnreachableError` and `ServerError` say what to do next by their names. `CapacityError`, a kind of `ServerError`, means the service had no machine for your session and stopped looking: what was uploaded is still there, so try again after a while. `KeyRetiredError` means this device stopped using one of its secret keys in the middle of a request: the next request makes a new one first, by itself, and is then answered. What a device can refuse by itself, such as a text too long or labels it was never taught, is refused before it is sent and before a session is opened (the first use of a model sets the device up first).

## The source

Everything this package does on your device can be read. The package holds its TypeScript source in `src`, beside the compiled files with their source maps. The WebAssembly module is compiled from Rust; `wasm/SOURCE.md` names the commit and says how to build it. All of it is at [github.com/blindapi/blindapi-client/tree/v0.1.0a9](https://github.com/blindapi/blindapi-client/tree/v0.1.0a9). What you may do with the source is in `LICENSE`.

## Changes

What changed in each version, and what a program has to change with it, is in [CHANGELOG.md](https://github.com/blindapi/blindapi-client/blob/v0.1.0a9/CHANGELOG.md).
