# blindapi

The Python client for [BlindAPI](https://blindapi.ai): models that run in the cloud on data only your device can read. Your device makes the keys, encrypts every page and text before it is sent, and opens every reply. The service computes on what it cannot see.

- **Scribe** is a browser agent that fills in forms and sends them. The cloud never sees the page or the details it types.
- **Tacet** finds personal and health information in a text. The cloud never sees the text.
- **Heron** finds the named entities in a text: people, organizations, places and more. The cloud never sees the text.
- **Cascade** sorts a text into labels of your own. The cloud never sees the text, and your labels stay on your device.
- **Amber** turns a text into a vector, for searching and comparing texts by meaning. The cloud never sees the text.

Make an account at [app.blindapi.ai](https://app.blindapi.ai/register) with your Google account, and add funds there: requests are paid from the account's balance. Then sign this device in (below), or make an API key in the app for a program that runs by itself.

## Install

This is a pre-release, so `pip` needs `--pre`. Playwright is for filling in forms in a browser; the models that read text do not need it.

```sh
pip install --pre blindapi "playwright>=1.59"
playwright install chromium
```

## Sign in

A device signs in from a browser. The client shows an address and a short code; you open the address on this computer or any other, sign in to your account there, check that the page shows the same code, and allow the sign-in. No password is typed into your program or your terminal.

```python
client = BlindAPI("https://api.example")
# The service gives an address and a code, which this shows. Open the address in a
# browser, sign in there and allow the sign-in. No password is typed here.
signed = client.sign_in()
print("signed in as", signed.account)
```

The address and the code are written on standard error, whether or not you turned logging on, and are never in the log. A program with its own way of showing them passes `on_offer`, which is given `offer.address_with_code` (or `offer.address`) and `offer.code`. The sign-in is kept in `~/.blindapi`, a folder only you can read, so the next `BlindAPI()` finds this device signed in; `client.sign_out()` ends it. From a terminal, `blindapi sign-in --backend https://api.example` does the same.

### A program that runs by itself

A server, a scheduled job or CI signs with an API key that you make in the app at https://app.blindapi.ai, in place of a sign-in. Set `BLINDAPI_API_KEY` in its environment, or pass the key:

```python
# A key made in the app signs a program's calls. Keep it out of the code, like a password.
client = BlindAPI("https://api.example", api_key=os.environ["BLINDAPI_API_KEY"])
```

What the program passes comes first, then `BLINDAPI_API_KEY`, then `BLINDAPI_TOKEN`; passing both `api_key` and `token` is an error, and so is an empty one or a key that isn't one. A key goes only to the service the program names, never to the one a folder was signed in to. The key is never logged or shown. A key the service no longer takes raises `ApiKeyError`, which says whether it was revoked, has run out or isn't known, and where to make a new one. `client.sign_out()` doesn't end a key, since other programs may use it: revoke it in the app. The `blindapi` command takes `BLINDAPI_API_KEY` too.

The device's secret key lives in its folder, `BLINDAPI_HOME`. On a machine that starts anew each time, such as a container, give that folder a volume that stays. Otherwise every start makes and sends all of the device's keys again, which takes minutes, and counts as another machine of the account's (below). With Docker, for example:

```sh
docker run -e BLINDAPI_API_KEY -e BLINDAPI_HOME=/data/blindapi -v blindapi:/data/blindapi your-image
```

One API key may serve several machines, each with a folder of its own: each keeps its own keys beside the others', up to five machines for each kind of model. Past that, the one unused longest makes room, but never one used in the last day: then a sixth is refused (`RefusedError`, `too_many_machines`) until one has been idle for a day. Machines that share one store (below) are one device and count once. Set a new folder or store up once for each kind of model you use before several programs start on it, so that they don't each send keys of their own. A folder or a store belongs to one credential at a time: sign every program that shares it with the same API key, or with the same sign-in. Signing in again on a folder (`client.sign_in()` or `blindapi sign-in`) ends the sign-in it had, and the device goes on with its keys; one that goes from a sign-in to an API key, or back, makes and sends new keys. To replace an API key, revoke the old one in the app before you use the new one.

### A store of your own

On a platform whose disk is wiped at every restart, such as Heroku, a folder loses the device's secret key, and every start makes and sends all of its keys again and counts as another machine: a sixth start within a day is refused (`too_many_machines`). Give the client a store of your own instead, a database, Redis or a bucket, and the device keeps its secret key, its counts and everything else there:

```python
# Everything goes into the store sealed with BLINDAPI_STORE_KEY; the API key signs the calls.
store = PostgresStore(os.environ["DATABASE_URL"])
with BlindAPI("https://api.example", store=store) as client:
```

A store is any object with four methods: `get(name)`, `put(name, value)`, `remove(name)` and `compare_and_set(name, expected, value)`. The last keeps `value` only if what is there is `expected` byte for byte (`None` for nothing), in one step that no other write comes between, and says whether it did. The library counts what it sends under a key through it, so that two programs on one store never count short; a store without it is refused. Two more promises the library can't check, and depends on: `get` sees every write that has completed, from any program, so never a replica or a cache that lags behind (DynamoDB only with consistent reads, Redis only from its primary); and `compare_and_set` is one step for each name. It has to hold values of up to 100 MB, which rules out stores with small limits on one value. For Postgres:

```python
import os
import sys
from typing import Optional

from blindapi import BlindAPI


class PostgresStore:
    # One table: CREATE TABLE blindapi (name text PRIMARY KEY, value bytea NOT NULL).
    def __init__(self, url: str):
        import psycopg

        self.db = psycopg.connect(url, autocommit=True)

    def get(self, name: str) -> Optional[bytes]:
        row = self.db.execute(
            "SELECT value FROM blindapi WHERE name = %s", (name,)
        ).fetchone()
        return bytes(row[0]) if row else None

    def put(self, name: str, value: bytes) -> None:
        self.db.execute(
            "INSERT INTO blindapi (name, value) VALUES (%s, %s)"
            " ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value",
            (name, value),
        )

    def remove(self, name: str) -> None:
        self.db.execute("DELETE FROM blindapi WHERE name = %s", (name,))

    def compare_and_set(
        self, name: str, expected: Optional[bytes], value: bytes
    ) -> bool:
        # One statement each way, so no other write comes between the comparison and the write.
        if expected is None:
            done = self.db.execute(
                "INSERT INTO blindapi (name, value) VALUES (%s, %s) ON CONFLICT DO NOTHING",
                (name, value),
            )
        else:
            done = self.db.execute(
                "UPDATE blindapi SET value = %s WHERE name = %s AND value = %s",
                (value, name, expected),
            )
        return done.rowcount == 1
```

`examples/own_store.py` has the same for Redis (a Lua script that compares and writes in one step) and for S3 (conditional writes with `If-None-Match` and `If-Match`).

Everything the library puts in the store is sealed first, with `BLINDAPI_STORE_KEY`: 32 random bytes in hexadecimal (`python3 -c "import secrets; print(secrets.token_hex(32))"`), kept where your other secrets are and never in the store. Each thing is bound to its name. Whoever runs the store can't read anything in it, the secret key included, and can't move a thing under another name. Whoever has both the store's contents and `BLINDAPI_STORE_KEY` can read all of it. What a store's operator can still do is give back an older value it once held, or delete one. A count set back or deleted would let a key be used past its limit. The library takes a key whose count is gone, however much of it is gone, as used up and makes a new one. What it can't tell apart is a count put back to an older value, or the whole store put back to an earlier state at once: then the key goes on from the older numbers. Use a store you trust not to be rolled back or emptied, even if you don't trust it to be read. Where one storage holds several devices under names or prefixes of your own, give each its own `BLINDAPI_STORE_KEY`: the seal binds a thing's name, not the device, so one device's things could otherwise be copied over another's. Several machines that share one store are one device, with one secret key and one count, and don't take each other's keys away. A client with a store keeps no sign-in there: give it an API key (or a token).

## Your first request

```python
import sys

from blindapi import BlindAPI

# Read private text from a file or from standard input, never with input(): what is typed
# at Python's prompt is kept in its history file.
text = sys.stdin.read()

# progress=True shows how far a call is at a terminal; without it nothing is shown.
with BlindAPI("https://api.example", progress=True) as client:
    if not client.signed_in:
        # Once per device: this shows an address and a code to allow in a browser.
        client.sign_in()
    # The first request sets this device up, which takes a while.
    # The text is encrypted on this device before it is sent, and the replies are opened here.
    found = client.tacet.find(text)
# Leaving the block ended the session. An open session keeps a machine running.

for span in found.spans:
    print(span.label, text[span.start : span.end])
```

**At a terminal you can see how far it is.** With `BlindAPI(..., progress=True)`, or `BLINDAPI_PROGRESS=1` at a terminal, the client shows each step of a call with its time on standard error while the call runs, and takes that away before it returns. The first request says that it sets this device up, and a session says when a machine is being started for it. Without either the client writes nothing by itself, apart from a sign-in's address and code; `progress=False` keeps it silent whatever the variable says.

**For a program that runs by itself there is the log.** The client logs through Python's `logging` under the `blindapi` logger, and nothing is shown until you turn it on:

```python
# Every stage as a line of the log, in place of what a terminal shows.
logging.basicConfig(level=logging.INFO)
```

`logging.DEBUG` adds every request with its status and time. To turn this library down while the rest of your program logs, set its own level:

```python
# Only this library's warnings, whatever the rest of the program logs.
logging.getLogger("blindapi").setLevel(logging.WARNING)
```

No level logs your keys, your token, the text you send or anything that comes back.

**End your session when you are done.** A request opens a session, and an open session keeps a machine running for you until it has been idle for some minutes. Leaving the `with` block ends it; outside one, `client.close()` or `client.sessions.end()` does. `client.sessions.follow(session)` and `client.sessions.end(session)` take only a session of this device's: another device's is refused (`RefusedError`, `keys_not_ours`), and nothing of it is ended. A session your program opened is also ended when the program exits. If this device's keys are still being sent then, the session ends first. With `progress=True` the program stays until they are there and shows how far they are, and Ctrl-C ends that wait at once; without it, the program doesn't wait. Either way what has arrived stays, and the next run carries on where it stopped. Each device has a session of its own, and an account as many at once as the service allows: past that a request is refused (`too_many_sessions`) until another device's session has ended, by itself after some idle minutes or by leaving the `with` block there, or `client.close()`. Signing in again on the same folder is still the same device; any other new sign-in is a device of its own.

Nothing has to be set up by hand. The first request to a model sets this device up for it: the device makes its secret key, keeps it in `~/.blindapi`, and sends the service the keys it computes with. That first request takes a while; requests after it take seconds. If you don't use this device for a long time, the service deletes its keys. The next request then says so, makes new ones and sends them by itself. A session can take a while to be ready too, and its first line says what the wait is. A program that shows progress its own way is told the same things through two callbacks (`progress.describe()` and `session.describe()` are the lines; `session.cold_start` is the wait's explanation if you follow a session yourself):

```python
# A program that shows progress its own way hears each stage, logging or not.
client = BlindAPI(
    "https://api.example",
    on_set_up=lambda progress: print(progress.describe()),
    on_session=lambda session: print(session.describe()),
)
```

The secret key never leaves this device. A device has one for each kind of work (filling in forms, reading texts), made the first time you use a model of that kind; models that do the same kind of work share it. A key is used for a limited number of requests, and the client makes the next one by itself, in the background, well before they run out; the log says so. Where the service takes a device's keys in two uploads, the device is ready after the smaller first one and the rest follows by itself while you work (`client.device.rest` is that upload, `client.device.keys()` says what the service holds).

You can also set a device up ahead of time:

```python
# This device keeps its secret key in ~/.blindapi. The key never leaves it.
client = BlindAPI("https://api.example")
# Once per device, and safe to run again: it carries on where it stopped. With
# progress=True a terminal shows how far it is.
client.device.set_up(models=["scribe"])
```

## From a terminal

Installing the package also installs a `blindapi` command, which does the same things from a shell. `blindapi --help` lists them.

```sh
blindapi sign-in --backend https://api.example
blindapi find --file letter.txt
blindapi end
```

`find` prints what Tacet found in a text, a line each, reading the text from a file or from standard input. The first use of a model sets this device up for it and says so. `end` ends the session, which keeps a machine running while it is open.

## Fill in a form

A task is one thing you want done, in your own words. The service answers with the name of a saved detail, your device looks it up and types it, and a saved login is only ever typed on its own site.

```python
import os

from playwright.sync_api import sync_playwright

from blindapi import BlindAPI, Vault
from blindapi.playwright import PlaywrightBrowser

# This device is signed in already: `blindapi sign-in` in a terminal, or client.sign_in().
client = BlindAPI("https://api.example")
vault = Vault(
    {
        "login.parcelly.email": "maya.okafor@example.com",
        "login.parcelly.password": os.environ["PARCELLY_PASSWORD"],
    },
    sites={"parcelly": ["parcelly.example"]},
)

with sync_playwright() as playwright:
    browser = playwright.chromium.launch()
    page = browser.new_page()
    page.goto("https://parcelly.example/signin")
    result = client.scribe.run(
        PlaywrightBrowser(page), "Sign in to my Parcelly account.", vault
    )
    browser.close()

print(result.stop.reason)
for refused in result.held_back:
    print("held back:", refused.action, "-", refused.why)
```

Everything Scribe proposes is checked on your device before it touches the page. What the checks refuse is in `result.held_back`, with the reason, and is never typed.

### What the checks hold, and what they don't

Scribe checks where a form goes before it presses a button, once with the rest of the page and again just before the press. While a task runs on Playwright, it also looks at each form and link as it leaves the browser, in the page, in its frames and in the windows it opens, and stops one that would take something it typed to where it may not go. A saved login goes only to the site it was saved for. A card's number and its security code go only to the site they were typed on, or where that page's form or button sends them. Nothing typed goes over plain http, except to your own computer, and no password, card number or code is put into an address. Anything else, such as an email address, may go to any https site. Scribe tells a site by its address, so a page that a site serves for somebody else under its own address counts as that site's. Nothing is typed into a frame of another site than the page's, on Playwright or with another driver that says which frames a control is in. There are requests it doesn't see. If a site's answer sends the form on to another address, the browser goes there. A service worker of the site answers and sends requests by itself; `service_workers="block"` when you make the Playwright context turns those off. A route your program adds while a task runs is asked before this check, until the next thing Scribe does on the page. And it doesn't look at what a page sends after the task is over. A page's own script can do what it likes with a value as soon as it is typed. In a loop of your own that leaves out `task.guard`, or with a browser driver that has no `guard`, only the check before the press holds; a form that names no method and has no script to send it can then put what is in it, a password too, into the address of its own site. So give a task details only for sites you trust with them.

To fill a form and not send it, pass `submit=False`. No button is pressed then, whatever the task says, and the run ends with `not_sent`. A task can say it too ("fill it in, but don't submit it"), but Scribe doesn't understand every way to put it. The option is the sure one.

The checks look at whose details a field asks for, too. The vault is one person's. Where two parts of a page ask for the same kind of detail, or one part says that it is the person's, a detail goes only into a part whose title is plainly that person's, such as "Your details", "Patient" or "Shipping address". A part with any other title stays empty, and so does one that names somebody else or a company. A page with one part is filled under almost any title, with one exception: a field or a part for an address, a name or a number of another time or place ("Previous address", "New address", "Name at birth", "Backup phone") stays empty everywhere, because only you know which one the vault has. Each detail goes into one field only where a part of a form has several for it ("Phone" and "Work phone", "Player 1 name" and "Player 2 name"), the plain one or the first. A birth date goes in only where the field or its title speaks of birth. A field whose label names a condition ("Email to use if you lose access") stays empty. The titles are the headings, legends and bold lines of the page, and the words are read in English, from fixed lists. Look the form over before it's sent, above all a part for a second address, such as a mailing or billing address: with `submit=False`, Scribe leaves it filled in and unsent for that.

A kind of detail that the task rules out ("don't use my phone number") isn't typed, even where `allow` names it, and a sentence that can be read both ways counts as a no. A box is ticked for the usual agreement to a site's terms, for the sentence that what stands in the form is true, or where the task names it. Other boxes are left to you.

On a form in several parts, a part whose title doesn't clearly say that it's the person's can stay empty. The form is still sent without it, unless you pass `submit=False` or the site refuses. `result.held_back` lists what Scribe wanted to do and the checks refused, with the reason. It doesn't list a field or a box that Scribe passed over by itself.

`result.notes` says why Scribe stopped a form or link. Where something lies over what it wants to press and it gets no further, `result.in_the_way` says so.

A payment card is used only where your program allows it: `allow=["card"]`. The wording of a task never gives that leave by itself.

The page is read before a session is asked for, so a page that is closed fails at once and starts no machine. If you closed the browser, start Playwright anew (`sync_playwright().start()`) before you launch another: launching on a driver that has stopped hangs.

### Step by step

`run` is a loop you can write yourself, with Playwright or with any other browser driver. One of your own has to say which frames a control is in, from the browser and never from the page (`blindapi.scribe.Looked`); without that no login and no card is typed, and other details may be typed into a frame of another site. It writes a text into the very element that was looked at and never through the page's keyboard, which types to whatever has the focus.

```python
browser = PlaywrightBrowser(page)
# A form that would take what was typed where it may not go is stopped as it leaves.
with task.guard(browser):
    while True:
        # The page is encrypted here before it is sent, and the reply is opened here.
        # Each control is looked at in the live page before anything is typed into it.
        step = task.step(browser.snapshot(), look=browser.probe)
        if not isinstance(step, Act):
            break
        failed = []
        for call in step.calls:
            # The button that sends the form is looked at once more, just before it is pressed.
            if call.look_again and task.press_refused(call, browser.probe):
                continue
            try:
                browser.call(call.tool, call.arguments)
            except BrowserError as error:
                failed.append(f"{call.action}: {error}")
        task.browser_errors(failed)
```

A step gives back the calls to make, or says the task is over:

```python
if isinstance(step, Act):
    # Calls to make in the browser. Each one was checked on this device first.
    for call in step.calls:
        print(call.tool, call.action)
    # What the device refused to do, and why.
    for refused in step.held_back:
        print("held back:", refused.action, "-", refused.why)
else:
    # The task is over: "done" when the model says it is complete.
    print(step.reason)
```

## Find personal information in a text

```python
# The text is encrypted here before it is sent, and the replies are opened here.
found = client.tacet.find(
    text,
    on_progress=lambda progress: print(f"{progress.answered}/{progress.parts}"),
)
for span in found.spans:
    print(span.label, text[span.start : span.end])
```

A result always says whether the whole text was read. A stretch that could not be read is listed in `found.unchecked` and marked in the redacted text, and is never passed off as free of personal information.

```python
# Check that the whole text was read before trusting what was found in it.
if not found.complete:
    for stretch in found.unchecked:
        print("not checked:", stretch.start, stretch.end)
# Every finding is replaced by its kind, and anything unread by [unchecked].
print(found.redacted)
```

`found.clean` is true only when the whole text was read and nothing was found in it.

A text whose reply could not be used keeps the answer it got: ask again and you get the same one, and nothing is sent. The text goes again by itself after this device's key has been changed. That holds for every model that takes a text. If you decide that one text is worth sending again now, `find_again_by_hand` (for labels, `classify_again_by_hand`) does it. It is for a person, one text at a time, and not for a program that runs by itself, because the service can tell from it that its earlier reply could not be used.

## Find the entities in a text

```python
# The text is encrypted here before it is sent, and the replies are opened here.
found = client.heron.find(text)
# Each span is an entity; its label is one of blindapi.heron.ENTITY_TYPES.
for entity in found.spans:
    print(entity.label, text[entity.start : entity.end])
# A stretch that could not be read may hold entities: it is listed, never left out.
for stretch in found.unchecked:
    print("not checked:", stretch.start, stretch.end)
```

An entity is a `person`, an `organization`, a `location`, a `building`, an `event`, a `product`, a work of `art`, or an `other` named thing. The result is the `Found` that Tacet returns, with the same promise: `found.complete` says whether the whole text was read, and a stretch that was not is never passed off as holding no entity.

## Sort a text into your own labels

Teach Cascade your labels once: a sentence that describes each one and, if you have them, a few examples. They are kept on this device under the name you give them.

```python
# Your own labels: a sentence that describes each and, if you have them, examples.
taught = client.cascade.teach(
    "support",
    [
        Label(
            "billing",
            "Questions about invoices, charges, refunds and payment methods.",
            ["I was charged twice for my subscription this month."],
        ),
        Label(
            "shipping",
            "Questions about delivery times, tracking numbers and lost parcels.",
            ["My parcel has been stuck in transit for a week."],
        ),
        Label(
            "account",
            "Questions about signing in, passwords and profile settings.",
            ["I forgot my password and the reset email never arrives."],
        ),
    ],
)
# The labels are kept on this device as "support". Check that they were.
print(taught.kept, dict(zip(taught.labels, taught.taught)))
```

Then sort any text into them.

```python
# The text is encrypted here before it is sent, and the reply is opened here.
sorted_as = client.cascade.classify("support", text, most=3)
if sorted_as is None:
    # The reply could not be used. Asking again gives the same answer.
    print("no label")
else:
    # A label, and the next ones in order. No score comes back, by design.
    print(sorted_as.label, sorted_as.next)
```

What comes back is a label in your own words and, when you ask for more than one, the next labels in order, three at the most. No score, confidence or embedding is returned.

## The fast models

Tacet, Heron and Cascade each come as two models: the accurate one, and a fast one beside it with the same calls.

```python
# The fast one of the two models for this job, with the same calls. A session is with one
# model: end the open one before turning to another.
found = client.tacet.fast.find(text)
print(found.redacted)
```

`client.heron.fast` and `client.cascade.fast` are the other two. Tacet, Heron, Cascade and their fast ones share this device's keys, so turning to one needs no new key upload. The first use of each model still downloads its files. The two Cascades read a text differently, so teach your labels to the one you sort with. In a terminal, `blindapi find --model tacet-fast` does the same.

## asyncio

`AsyncBlindAPI` is the same client with awaitable calls, and `AsyncPlaywrightBrowser` is the adapter for Playwright's async API.

```python
async with async_playwright() as playwright:
    browser = await playwright.chromium.launch()
    page = await browser.new_page()
    await page.goto("https://parcelly.example/signin")
    result = await client.scribe.run(
        AsyncPlaywrightBrowser(page), "Sign in to my Parcelly account.", vault
    )
    await browser.close()
```

## What stays on your device

- The secret key. It is made on your device, kept in a folder only you can read, and is in no request, no error message and no log.
- The pages you visit and the texts you check, except encrypted under your key.
- Every decrypted reply, and whether a reply could be used at all.

Your saved details are used here: the service answers with the name of one, and your device looks it up and types it into the site you're on. What a site itself shows on its page is part of the page.

Several programs on one computer may use the same `~/.blindapi` at once: the device keeps count of what each key has sent, and the count is changed under the operating system's file lock, so every program's requests are counted. Keep the folder on one computer. On storage that several computers mount, share it only if that storage is known to honour file locks across all of them.

## Errors

Every error of the service or of a request is a `BlindAPIError`; a wrong argument raises Python's own `ValueError`. `RefusedError` carries the service's `code`, which is what a program reads (`not_granted` for an account that wasn't made at app.blindapi.ai); `NotSignedInError`, `NotSetUpError`, `UnreachableError` and `ServerError` say what to do next by their names. `CapacityError`, a kind of `ServerError`, means the service had no machine for your session and stopped looking: what was uploaded is still there, so try again after a while. `KeyRetiredError` means this device stopped using one of its secret keys in the middle of a request: the next request makes a new one first, by itself, and is then answered. What a device can refuse by itself, such as a text too long or labels it was never taught, is refused before it is sent and before a session is opened (the first use of a model sets the device up first).

## The source

Everything this package does on your device can be read. Its source, Python and Rust, is at [github.com/blindapi/blindapi-client/tree/v0.1.0a9](https://github.com/blindapi/blindapi-client/tree/v0.1.0a9), the tag the package was built from, and in the source distribution on PyPI. `blindapi --version` names the commit. What you may do with the source is in `LICENSE`.

## Changes

What changed in each version, and what a program has to change with it, is in [CHANGELOG.md](https://github.com/blindapi/blindapi-client/blob/v0.1.0a9/CHANGELOG.md).
