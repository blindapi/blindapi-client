# Changes

## 0.1.0a9 (Python), 0.1.0-alpha.7 (npm)

This version is about Scribe. In our own tests on made-up pages, 0.1.0a8 (npm 0.1.0-alpha.6) often typed the person's own details into the parts of a form that ask for somebody else's, and pressed the button though the task said not to submit. Earlier versions have the same gap. Please update if you use Scribe.

**What a program has to change**

- **A run can end with a new reason, `not_sent`:** the form was filled as far as Scribe could, and not sent because the program or the task says so. `done` is false for it. A program that lists every reason has to know this one.

**New**

- **`submit=False`** (`submit: false` in npm, `--no-submit` for the `blindapi step` command): the form is filled and no button is pressed, whatever the task says. This is the sure way to say it.

**Changed**

- **A task that says not to submit, send, press, click or continue gets no button pressed,** and neither does one that says you'll send it yourself. Words in a task such as "don't send it" aren't always understood, so `submit=False` is the sure way.
- **A saved detail is typed only into a part of the page that is for the person in the vault.** Where two parts of a page ask for the same kind of detail, or one says that it is the person's, a detail goes only into a part whose title is plainly that person's ("Your details", "Patient", "Shipping address"). Every other part stays empty, and so does one that names somebody else or a company (an emergency contact, a spouse, an employer, a second applicant) and a field whose label or hint says that it is theirs. A page with one part is filled as before, under almost any title. So on a form in several parts, a part whose title doesn't clearly say that it's the person's can stay empty.
- **Details of another time or place stay empty:** an address, a name, an email or a phone number under a title or label such as "Previous address", "New address", "Temporary address", "Property address", "Name at birth" or "Backup phone", also on a page about one person. Only you know which one the vault has.
- **A box is ticked only for the usual agreement to a site's terms, for the sentence that what stands in the form is true, or where the task names it.** A box that states anything else ("I have been convicted of a crime"), or speaks for somebody else, is left to you.
- **A kind of detail that the task rules out isn't used:** "don't use my phone number", "without my address", "everything except my date of birth". Before, naming it was enough to allow it. It isn't used either where `allow` names it.
- `held_back` (`heldBack`) has the reasons for all of this. It lists what Scribe wanted to do and the checks refused, not every field that was left empty.
- A box that is ticked already is left ticked. Before, Scribe could click it again at every step, which took the tick out and put it back until the task ran to its limit of pages.
- A date of birth goes only into a field that speaks of birth, or that stands under a title that does. Before, it also went into "Appointment date" and into a field that is only called "Date".
- Where a part of a form has several fields for one kind of detail ("Phone" and "Work phone", "Player 1 name" and "Player 2 name"), yours goes into one of them, the plain one or the first. "Work email" alone is filled as before. A field whose label names a condition ("Email to use if you lose access") stays empty.
- Where a part, a field or a box was left empty, the form is still sent without it, as before, unless `submit=False` is set or the site refuses. Look at `held_back` after a run, or set the option and look the form over.

How the checks decide is in the README, under "What the checks hold, and what they don't". They change nothing about what is sent to the service.

## 0.1.0a8 (Python), 0.1.0-alpha.6 (npm)

**What a program has to change**

- **Update every machine of an account.** Once a machine on 0.1.0a8 (npm 0.1.0-alpha.6) has sent its keys, a machine of the same account on 0.1.0a6 or 0.1.0a7 (npm alpha.4 or alpha.5) can go on with requests on the keys it has, but is asked to update (`update_needed`, a `RefusedError`) the next time it renews or sends keys, or checks them. One on 0.1.0a5 (npm alpha.3) or older can't open another session: it is asked to update at its next one. And set a new machine up with this version: an earlier one is asked to update before it has sent anything, or at its first session at the latest, while another machine of the account is signed in and has keys.

**New**

- **Several machines under one account each keep their own keys,** up to five for each kind of model, and don't take each other's away any more. Past five, the one unused longest makes room, but never one used in the last day: then the sixth is refused with `too_many_machines`. Each machine has a session of its own, up to as many as the service allows (`too_many_sessions` past that). Machines that share one store are still one device.

**Changed**

- On an account allowed one session at a time, a second machine is refused (`too_many_sessions`) while the first one's session is open, until it ends. Before, the second machine's keys pushed the first one out.
- **A device takes only its own session.** `client.sessions.follow(session)` and `client.sessions.end(session)` are for a session of this device's: passed another device's, they are refused (`keys_not_ours`, a `RefusedError`) and nothing is asked of the service. If the service answers a `follow` with another session than the one asked after, that is a `ProtocolError` and no session is returned. A session that has ended is still returned by `follow`, so that a program hears why, and `end` on it does nothing. Where this device's key was renewed since, both go by the session that took the place of the one passed.
- **Signing in again on the same folder, or in the same site's storage in a browser, ends the sign-in it had before,** once the new one works, so that the device goes on with the keys it has sent. Before, the earlier sign-in stayed good; the READMEs of 0.1.0a7 called the new one a device of its own, which wasn't so. A program still running with the earlier sign-in has to be started again, and an open tab loaded again. Where the earlier one can't be ended, the new one still counts, and the log and `SignedIn.note` say what to do. Another device's sign-in is never ended, nor an API key.
- Programs that share one folder or store and renew its key at the same moment share the work, so that each part of the new keys is normally sent once; on a slow connection, and more often in npm, some parts go more than once. Before, each could send all of them, and one could fail once with `link_refused`. If a dozen or more programs start on one store over a slow connection, the second upload can stop for good. The device goes on working with the keys of the first; `client.device.send_rest(again=True)` (`client.device.sendRest({ again: true })`) sends the rest. All of those programs have to be on this version: one on an earlier version still sends everything itself. The very first set-up is not shared so: set a new folder or store up once for each kind of model you use (`blindapi setup`, or one program's first request) before you start several programs on it.
- In a page, use a `token` given to the client or a sign-in, not both on one site: going back and forth between them in the same storage makes and sends new keys each time, each time counts towards the three in 30 days, and each set of keys stays as one of the account's machines.
- In Python, `sign_out()` takes every step even when Ctrl-C comes in the middle, and then raises the interrupt.
- `Taught`'s old `cut_short` (`cutShort`), which 0.1.0a5 said would go in the next version, is still there; use `texts_cut_short` (`textsCutShort`).

## 0.1.0a7 (Python), 0.1.0-alpha.5 (npm)

**What a program has to change**

- **Stop every program of 0.1.0a6 or earlier before a program of 0.1.0a7 uses the same folder or store.** An older program writing there wipes out what the newer one notes about requests still under way. That can make the newer one count a failed reply as none, so a key could be used past its limit. Running both versions on one folder or store at once isn't supported.

**New**

- **A store of your own,** for a platform whose disk is wiped at every restart: `BlindAPI(..., store=...)`, `new BlindAPI({ ..., store, storeKey })`. A store is anything with `get`, `put`, `remove` and `compare_and_set` (`compareAndSet`): a database, Redis or a bucket. Everything the library puts there is sealed with `BLINDAPI_STORE_KEY` (or `storeKey`), so whoever runs the store can't read it. The store has to see every completed write at once and must not be rolled back; the README says why and has examples for Postgres, Redis and S3. Several machines that share one store are one device.
- A key whose count has gone missing is taken as used up, and the library makes a new one.

**Changed**

- **Requests sent side by side under one key are fewer at a time.** A request now holds the replies it could still have fail against the key until it is settled, so a program that sends several pages or texts at once under one key can be told "send this again in a moment" (a `ServerError`, which may be retried) even with no failed replies. Requests one after the other aren't affected.
- In npm, a store a page passes in a browser must have `update` (one step); there is no read-then-write any more. A store of a Node program's own needs `compareAndSet` instead, and is sealed.

## 0.1.0a6 (Python), 0.1.0-alpha.4 (npm)

**New**

- **API keys.** A program that runs by itself (a server, a job, CI) can be signed with a key made in the app at https://app.blindapi.ai, in place of a sign-in: `BlindAPI(..., api_key=...)`, `new BlindAPI({ ..., apiKey })` or `BLINDAPI_API_KEY`, which the `blindapi` command takes too. What the program passes comes first, then `BLINDAPI_API_KEY`, then `BLINDAPI_TOKEN`, and passing both a key and a token is an error. The key is never logged or shown.
- A key the service no longer takes raises `ApiKeyError` (a kind of `NotSignedInError`), which says whether it was revoked, has run out or isn't known, and where to make a new one. Signing out doesn't end a key, since other programs may use it: revoke it in the app.
- Where a program signed with a key starts with a new folder and its keys would replace the account's, the log warns before they go: on a machine that starts anew each time, keep `BLINDAPI_HOME` on a disk that stays.

**Changed**

- **A program no longer waits at its end for the rest of its keys unless it asked to see its progress.** With `progress=True` (`progress: true`) it stays and shows how far they are, as before, and Ctrl-C ends that wait. Without it the program ends its session and leaves, unless it waits for the keys itself (`client.device.rest.wait()` in Python, `await client.device.rest` in Node, or a set-up told to wait). Either way what has arrived stays, and the next run carries on.
- Before a session, the device checks that the keys the service holds for the account are its own, and sends its own where they aren't.
- **The first session after updating sends this device's keys once more**, because notes from earlier versions don't say which key they belong to: about 2.3 MB for Scribe; for Tacet, Heron and Cascade (one key between them) the smaller first part, with the rest following in the background. It doesn't count toward the three times in 30 days.
- `blindapi setup` says to name the model with `--model` where the service has several.

**Fixed**

- Date and time fields get the value in the form the field takes (a date as `1991-04-23`), whatever form the saved detail has. 0.1.0a4 left such a field empty without saying so; 0.1.0a5 said it wasn't written.
- A token or key that a service or a gateway repeats back is in none of the library's errors.
- An empty or malformed API key or token is an error, instead of falling back to another credential.

## 0.1.0a5 (Python), 0.1.0-alpha.3 (npm)

**New**

- **Keys the service no longer has are sent again by themselves.** The service deletes keys that aren't used for a while, and you can delete them there. The next request then says why, makes new ones and sends them. Before, it was an error. A device does this at most three times in 30 days for each kind of key: Scribe has one, and Tacet, Heron and Cascade share another.
- **At a terminal you can see how far things are:** each step with its time, and a bar for the one that is running. It shows when you ask for it, with `BlindAPI(..., progress=True)`, `new BlindAPI({ ..., progress: true })` or `BLINDAPI_PROGRESS=1` at a terminal; without that the library writes nothing by itself apart from a sign-in's address and code.
- Where something lies over what Scribe wants to press and it gets no further, `in_the_way` (`inTheWay`) on the result says so.
- **A disk with too little room is found out first.** Before a model's files are downloaded or keys are made, the library looks at how much is free where it keeps its things. If that is too little, it stops there and says how much it needs. The keys that are uploaded are never on your disk. In a browser it goes by the browser's own estimate for your site, and a store of your own is asked only if it has `room()`.
- A task whose session is over goes on in a new one, where it had opened the session itself.
- A task that is called off in the middle of a step (Ctrl-C, or a cancelled task of `asyncio`) is over: its page may have been sent, and it is not sent again.

**What a program has to change**

- **A browser driver of your own** (`Browser`) gives each look as a `Looked`, with the frames the control is in as the driver knows them, never as the page says. Without them no login and no card is typed. Its calls act on the element that was looked at, and a text is written into that one, not typed to wherever the focus is. The Playwright adapters do all of this.
- **A program that makes a step's calls itself** runs its loop inside `task.guard(browser)`, which gives it the check that `run` makes as a form leaves the browser (below).

**Changed**

- What `teach` gives back says how many texts were cut short under a name of its own, `texts_cut_short` (`textsCutShort`). The old name, `cut_short` (`cutShort`), goes in the next version.
- Tacet, Heron and Cascade share one set of keys. A device that has keys for Tacet or Heron sends none for Cascade any more. Labels that were taught stay.
- The time left is never shown to go up. Where the service's estimate does, it says "slower than usual". The log has a line for a session only when its words change, and while nothing changes it says every half minute that the wait goes on.

**What is safer**

- `run` looks once more at the moment a form or a link leaves the browser: one that would take something Scribe typed to a place it may not go, or a password into an address, is stopped, and `notes` on the result says so. It can't follow what a site's answer does after that: a redirect goes where the site sends it.
- The browser driver's own error text is shown nowhere any more, because it may repeat what was typed. `browser_errors` (`browserErrors`) names the kind of trouble in the library's words, and so does a `BrowserError`. In a loop of your own, show what `task.browser_errors` (`task.browserErrors`) gives back.
- Where the check on what leaves the browser can't be set up, the task stops with a `NotGuardedError`. That is no `BrowserError`, so a loop of your own stops too.

**Fixed**

- Scribe takes the site a field is on from the browser and not from the page, so a page, or a frame of another site in it, can't pass for another site and be given logins, cards or other details. What Scribe types goes only into the field it looked at, so a login or anything else can't end up in another site's frame on the way. Update if you use Scribe.
- A page that keeps an answer back can't stop a Python program that uses Playwright's sync API for good any more.
- Both packages said that Playwright 1.56 was enough. They need 1.59.
- Scribe's list of browser errors could show a value that was typed, a password too. If your program logged `browser_errors` (`browserErrors`) with 0.1.0a4 (0.1.0-alpha.2 on npm) or earlier, look through those logs.

## 0.1.0a4 (Python), 0.1.0-alpha.2 (npm)

**What a program has to change**

- **The card is used only where the program allows it.** Scribe no longer takes leave to use a saved card from the words of a task. Pass `allow=["card"]` with the task (`--allow card` for the `blindapi` command). Without it the card's fields are not filled, and the result says why.
- **A program that makes a step's calls itself looks at a button once more before it presses it.** A call of a step says whether to (`look_again`, `lookAgain`), and `task.press_refused(call, look)` (`task.pressRefused`) says why not, if it must not be pressed. `run` does it by itself.
- **What a session says of itself is shorter.** Its states are `queued`, `starting`, `ready`, `ended` and `failed`; its `reason` is one of a short list; `estimate` is a number of seconds. Its `step`, `progress`, `detail`, `chain` and `restart` are gone, and so are a page's `failure` and `failure_detail` and the call `on_whole_keys`. A page's and the usage's computing time is `compute_seconds` (`computeSeconds`), where the service says it.

**What is safer**

- The library reads only the model files it carries by their hash. A model that is not among them needs a newer version of the library, which says so.
- Scribe checks where a form goes before it presses a button, and looks again just before the press. This is a check of the page's own markup: a page's script can do what it likes with what is typed into it.
- The wait for a session has an end, whatever the service answers: an hour at the most.
- Links are followed over HTTPS only, or to your own machine where the service itself runs there.

**New**

- The source of the client is public. Each package names the commit it was built from, and the npm package holds its source.
- `CapacityError`: the service had no capacity for a session.
- A text whose reply could not be used is not sent again under the same key; a call for doing so by hand is named as that (`find_again_by_hand`, `classify_again_by_hand`; `findAgainByHand`, `classifyAgainByHand`).
- A newer release of a model is taken with the next session, and needs no new keys where its encryption parameters are the same.
- The lines you read while waiting are shorter, and a shortage of machines is said as what it is.

**Fixed**

- Python: a program that made its client inside a function could end and leave its session open until the service ended it. The session is now ended when the program exits, wherever the client was made. On 0.1.0a3 and earlier, use `with BlindAPI(...) as client:` or call `client.close()`.
- A program that ends while its keys are still being sent ends its session first and then finishes sending them. An upload that was cut off is taken up again by the next program that asks for anything.
- `client.scribe.run` reads the page before it asks for a session, so a closed page fails at once and opens no session.
- Python: a request that fell into a connection the service had just closed no longer fails.
