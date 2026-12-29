# BlindAPI client: the source

This is the code that runs on your device when you use [BlindAPI](https://blindapi.ai): the Python package `blindapi`, the npm package `blindapi`, the `blindapi` command, and the Rust library all three are built on. It is public so that you don't have to take our word for what leaves your device. You, or your coding agent, can read it, build it, test it and compare it with what you installed.

To use the library, start with [python/README.md](python/README.md) or [typescript/README.md](typescript/README.md). This page is for checking it.

## What leaves your device

Everything the service needs to compute on is encrypted here first, under a secret key made here. The service also sees some things in the clear, and those are listed too.

| | |
|---|---|
| **Never sent** | Your secret keys. The numbers decrypted from a reply, and what was found in a text. The names of your own labels (Cascade), unless you write them into a description or an example. Whether a reply could be used, though the service can see that a device gave up a key, which happens after three that couldn't. |
| **Not readable by the service: used here, or sent encrypted** | Your vault: the names, addresses, card numbers and passwords you give Scribe to type. The form's part of a page, with its address left out, and your task. The actions Scribe proposed in the step before, with the names of the vault's entries (`$email`) and not the values, and what went wrong with them in your browser, as one of nine fixed sentences of the library's ([sdk/src/browser.rs](sdk/src/browser.rs)), never in the browser's own words. Which kind of login you have for this site (`username`, `email` or `none`). Texts for Tacet, Heron, Cascade and Amber, and the descriptions and examples of the labels you teach Cascade. |
| **Sent in the clear** | Your account's token, or the API key a program is signed with. The model you use. When you sign in, open a session, send a request and end the session. How many ciphertexts each request has and how they are packed, which tells roughly how long a page or a text is. The public keys the service computes with, and their sizes and hashes; they are made from the secret key, and are meant to be public. Ids and hashes of your keys, sessions and requests, which kind of model a key is for, which encryption parameters it uses, and when it is replaced. When you sign a device in: a name for the device, which is your computer's name unless you give another (in a browser it is "a browser"), and the codes of the sign-in. As with any web request, your internet address. |

Two things to know about the vault:

- **The device types your saved details.** The service answers with the name of a vault entry for each field, and the device looks up the value and types it. What a site itself shows on the page is page text, and is sent encrypted; so is the task you write. Before that, the device puts the names of vault entries in the place of some of what it finds there: [page/src/vault.rs](page/src/vault.rs) and [page/src/spotted.rs](page/src/spotted.rs) say of what, and where not.
- **The site you fill in gets the values, of course.** The device checks each one first: the right kind of field, the site the login was saved for, and never over plain http except to your own computer. A card is used only when the program allows it (the `allow` option with `card`), whatever the task says. The browser driver you connect sees the values too.

## Follow it in the code

All three packages run the same Rust code. The Python and TypeScript parts hand it your arguments and give back its answers. Every request to the service or its storage goes through one function in Python and the command, and one in Node and a browser. The exceptions are yours: a program can pass a `transport` (Python) or `fetch` (TypeScript) of its own, which then does the sending; and in a web page the browser loads the package's own files (the WebAssembly module, a worker) from wherever you serve them.

| Step | File | Function |
|---|---|---|
| Every request is put together | [sdk/src/api.rs](sdk/src/api.rs) | `Api::call` (to the service), `link_request` (to storage links) |
| Every request is sent, in Python and the command | [sdk/src/native.rs](sdk/src/native.rs) | `Http::once` |
| Every request is sent, in Node and a browser | [typescript/src/native.ts](typescript/src/native.ts) | `sender` |
| The device signs in | [sdk/src/signin.rs](sdk/src/signin.rs) | `begin_sign_in`, `finish_sign_in` |
| A page is read, on the device | [sdk/src/task.rs](sdk/src/task.rs), [page/src/snapshot.rs](page/src/snapshot.rs) | `Task::read`, `parse`, `form_region` |
| Which site a field is on is asked of the browser | [python/blindapi/playwright.py](python/blindapi/playwright.py), [typescript/src/playwright.ts](typescript/src/playwright.ts), [page/src/rules.rs](page/src/rules.rs) | `probe` in both, `placed` |
| Saved passwords, card numbers and security codes are looked for in a page | [page/src/vault.rs](page/src/vault.rs), [page/src/spotted.rs](page/src/spotted.rs) | `Vault::hidden`, `without_secret` |
| What the model reads is written | [page/src/prompt.rs](page/src/prompt.rs) | `Prompt::build`, `compact` |
| A text is read and cut into windows | [text/src/lib.rs](text/src/lib.rs), [page/src/encoder.rs](page/src/encoder.rs) | `Reading::new`, `EncoderModel::cut` |
| Numbers are encrypted | [sdk/src/step.rs](sdk/src/step.rs), [sdk/src/vectors.rs](sdk/src/vectors.rs), [crypto/src/ct.rs](crypto/src/ct.rs) | `Keys::sealed`, `EncoderKeys::seal`, `Sealer::seal_parts` |
| Ciphertexts go up and the reply comes down | [sdk/src/device.rs](sdk/src/device.rs) | `Core::page`, `Core::exchange` |
| A reply is checked and opened, on the device | [crypto/src/ct.rs](crypto/src/ct.rs), [sdk/src/step.rs](sdk/src/step.rs) | `Sealer::open_reply`, `Keys::open_rows` |
| Labels become actions, and each is checked | [page/src/actions.rs](page/src/actions.rs), [page/src/rules.rs](page/src/rules.rs) | `reply`, `judge_step`, `Filled::may_press` |
| A form or link is looked at as it leaves the browser | [page/src/leaving.rs](page/src/leaving.rs), [sdk/src/leaving.rs](sdk/src/leaving.rs), [page/src/rules.rs](page/src/rules.rs) | `Carried::of`, `Leaving::may_leave`, `may_leave` |
| A text is written into the field that was looked at | [page/src/write.js](page/src/write.js), [python/blindapi/playwright.py](python/blindapi/playwright.py), [typescript/src/playwright.ts](typescript/src/playwright.ts) | the whole script, and `call` in both |
| The vault's values are used | [page/src/actions.rs](page/src/actions.rs), [page/src/vault.rs](page/src/vault.rs) | `BrowserCall::of`, `Vault::resolve` |
| Secret keys are made | [crypto/src/secret.rs](crypto/src/secret.rs), [crypto/src/sample.rs](crypto/src/sample.rs) | `Secret::fresh`, `secret` |
| The public keys are made and sent | [crypto/src/keys.rs](crypto/src/keys.rs), [sdk/src/upload.rs](sdk/src/upload.rs) | `KeyMaker`, `send_bundle` |
| Keys are kept on a computer | [sdk/src/native.rs](sdk/src/native.rs) | `Folder`: `~/.blindapi`, on macOS and Linux for your user alone (0700, files 0600), not encrypted on the disk |
| Keys are kept in a browser | [typescript/src/browser.ts](typescript/src/browser.ts) | `IndexedDBStore`: encrypted under a key the browser won't export (one left by an older version is encrypted when it is next read) |
| The limits on a key | [sdk/src/tally.rs](sdk/src/tally.rs) | `PAGE_BUDGET`, `RELEASE_BUDGET`, `FAILED_REPLIES` |
| A key is replaced | [sdk/src/rotation.rs](sdk/src/rotation.rs), [sdk/src/rotation.md](sdk/src/rotation.md) | `Core::renew` |
| Keys the service no longer has are made anew | [sdk/src/gone.rs](sdk/src/gone.rs) | `Core::mend` |
| Which encryption parameters are accepted | [crypto/src/chain.rs](crypto/src/chain.rs) | `PINS`, `Chain::pinned` |
| Which model files are accepted | [sdk/src/model_files.rs](sdk/src/model_files.rs) | `MODEL_FILES` |
| What the logs say | [sdk/src/logs.rs](sdk/src/logs.rs) | its first comment |

The tests in `sdk/tests` run the library against a service that lies: forged replies, limits raised from outside, a wrong model, other parameters, a key change that never happened. `budget.rs`, `replies.rs`, `classes.rs` and `rotation.rs` are good ones to start with. [sdk/src/lying-server.md](sdk/src/lying-server.md) goes through what such a service can say, one answer at a time, and what each could still tell it.

## What this doesn't protect you from

- **The strength of the keys.** The main key's parameters are inside the published table for 128-bit classical security. The device also makes a helper key, which is sparser than that table covers; its size rests on the authors' own estimate, which isn't in this repository and doesn't count the newest published attacks on such keys. The limits on a key (how many requests it serves, and how many failed replies end it) were chosen by the authors, to stop a key long before a published attack that learns from replies has what it needs. No outside cryptographer has reviewed the parameters or the limits yet. The scheme is lattice-based (ring learning-with-errors), the family the post-quantum standards are built on; we claim no specific security level against quantum computers.
- **A service that computes something else.** Encryption hides your data. It doesn't prove that the answer is right. That is why the device checks every action before it touches a page, and gives up a key after three replies that fail its checks.
- **A site you shouldn't trust.** The device holds what it types to these places: a saved login (the user name too) goes only to the site it was saved for; a card's number and code only to the site they are typed on and where that page's form or button sends them; a password, card number or security code never into an address; and nothing over plain http, except to your own computer. Anything else, such as an email address, may go to any https site that a form sends it to. The device checks this before it presses a button. While `run` works on a task on Playwright, it checks it again for each form and link as it leaves the browser. That second check also stops a form that names no method when it would put one of those three into the address, which the check before the press can't tell. In a loop of your own that leaves out `task.guard`, or with a browser driver that has no `guard`, there is only the check before the press, and such a form isn't stopped. No check here can stop a page's own script from reading a value as soon as it is typed and sending it in a way of its own, or from lying about a field: whether you can see it, what kind it is, where its form goes. Which site a field is on, the browser says and not the page, and nothing is typed into a frame of another site than the page's. A site is told by its address, so a page that a site serves for somebody else under its own address counts as that site's. A text is written into the very field that was looked at, not typed to wherever the focus is. A browser driver of your own has to do the same, and to say which frames a control is in (`Looked`). Without the second, no login and no card is typed, and other details may be typed into a frame of another site. The device also doesn't see where a site's answer sends a form on to, what a service worker of the site sends, or what a route that your program adds meanwhile answers first. The rules hold a page to its markup, not to its intentions, so only save details for sites you trust with them.
- **What the traffic itself says.** The service sees when requests come, how many there are and how large they are. How many pages a form takes depends on what the replies said, and the service computes the replies. A mode that is meant to give form tasks the same number and size of requests is in [sdk/src/shape.rs](sdk/src/shape.rs), with what it doesn't cover; it is off unless a program asks for it.
- **Your own device.** Whoever can read your files or run code as you can read your keys.
- **What your program does with a result.** Don't send results back to the service or let it see which requests you repeat. [sdk/src/unanswered.md](sdk/src/unanswered.md) explains why.

[SECURITY.md](SECURITY.md) says how to report a problem.

## Build it and run the tests

You need [Rust](https://rustup.rs). The libraries are fetched by version from the lock files.

```sh
cargo test --workspace --exclude blindapi-python       # the library
(cd python && uv sync && uv run pytest)                # the Python package (needs uv)
(cd typescript && npm ci && npm test)                  # the npm package (needs Node 24)
```

These builds are made with the feature `test-only`, which lets in small made-up encryption parameters so that the tests are quick. A package for users is built without it, and `ci/check-artifacts.py` looks for the marks of a test build in a finished package.

## Compare it with what you installed

**Which commit a package comes from.** For Python, `blindapi --version` prints it, and the package's page on PyPI links to it. For npm, it is `gitHead` in `package.json` and is named in `wasm/SOURCE.md`. A release's commit has a tag here.

**What you can compare without building.** The Python files in a wheel, everything in the source distribution, and the TypeScript in the npm package's `src` are files of this repository. In the source distribution, `pyproject.toml`, `Cargo.lock` and the `Cargo.toml` files are arranged for packaging, and `README.md` is `python/README.md`.

**What you have to build.** The compiled Rust in the wheels, and the WebAssembly and JavaScript in the npm package:

```sh
git clone --branch v0.1.0a9 https://github.com/blindapi/blindapi-client && cd blindapi-client
ci/build-release.sh ../built            # everything; needs a Mac, rustup, uv and Node
shasum -a 256 ../built/*.whl ../built/*.tar.gz ../built/*.tgz
```

`ci/build-release.sh ../built npm` builds the npm package alone. The versions of the compiler and the packaging tools are fixed in the repository, and every date is the commit's, so that the same commit gives the same files.

**What we compared.** We built all six files of 0.1.0a9 and 0.1.0-alpha.7 twice from the commit that the tag `v0.1.0a9` names, in two clones in different folders on one Intel Mac (macOS 15.8.4, Xcode 16.2, Node 24.18.0, npm 11.16.0). Five of the six are the same in both builds, byte for byte. The wheel for Apple silicon isn't: 23 of its 2,058,459 machine instructions differ. We compared them one by one. They are in four loops of the same shape, where the compiler did the same additions in another order, and the sums are the same. The library's own id, its signature and the wheel's list of hashes differ with them. We publish the first build. So if your wheel for Apple silicon has another hash, that alone doesn't mean that anything is wrong. Nobody has built the files on a second machine yet. If yours differ otherwise, please tell us, with the versions you used. These are the SHA-256 of the files we publish:

| File | SHA-256 |
|---|---|
| `blindapi-0.1.0a9-…-macosx_11_0_arm64.whl` | `8dff7b1f2d4c2ebb21097869d7e68c2063e47eee670d372ac47f7b0bfb2b44a7` |
| `blindapi-0.1.0a9-…-macosx_10_12_x86_64.whl` | `9cedcd9e9dc53b3d39c8e0dd293088be312b544f92ee32e6014362673f4343d4` |
| `blindapi-0.1.0a9-…-manylinux_2_17_aarch64.whl` | `1bbc57b7d67811aaa471240c83bf2aa8f0ac7098fd6ec684805ee294340d355b` |
| `blindapi-0.1.0a9-…-manylinux_2_17_x86_64.whl` | `d1e7d865983aba9758ede76b5851ba9a6c50443e060329c248356ee4b0020bc5` |
| `blindapi-0.1.0a9.tar.gz` | `500a269d1991b68e7361d0c526d93cc3df849c6ba602dc994517ab231d3c837c` |
| `blindapi-0.1.0-alpha.7.tgz` | `cb994c7e25a5ce1ebb338d4a92b93170fdcb52d9b1fb34c63820947fac3acfb6` |

## Check it with your coding agent

Clone this repository, open your coding agent in it, and paste this:

```text
You are auditing the source code in this repository: the client library of BlindAPI, a service that runs models on encrypted data. The company says that your user's saved details (the "vault"), page text, texts and secret keys never leave the device in a form the service can read. Don't trust that, the README or the comments. Try to prove it wrong from the code.

1. List every place where data can leave the device: every network request, and also subprocesses, logs, files outside the key folder, and browser calls. For each: the file and function, what bytes go out, to which address and who chose that address, and what kind of thing they are: readable private data, private data that is encrypted, public keys (made from the secret key by design), or data about the request (sizes, counts, times, names).
2. For each request body, trace back to where its bytes come from. Try to find a path by which a vault value, page text, a text given to a model, a secret key, a decrypted reply or anything computed from one goes out unencrypted. Error paths, retries, logging, key renewal and the Python and TypeScript layers count too.
3. Assume the service lies. For each thing it sends (release description, encryption parameters, model file, links, replies, error texts, limits), say what the code checks and what a lying service could still learn or cause, including from the number, size and timing of requests.
4. Check that encryption uses fresh system randomness each time, that no made-up or test parameters can be used in a build for users (the feature `test-only`), and that the limits on a key can't be changed by the service.

Read the code itself, not only the files the README names, and search for other ways out. Run the tests if you can. Don't contact the service, and don't send this code or any private data anywhere.

Report: first any finding, worst first, with the file, the line, and the steps by which it would happen; then the full list from step 1, as a table; then what you could not verify and why (what isn't in this repository, what you only read and did not run). Say plainly if you found nothing, and keep apart what the code proves and what you had to take on trust.
```

The two things an agent most often gets wrong here: it takes a build for tests for the real one (look for `test-only`), or it reads a comment and doesn't check the code under it. If it finds something, please tell us: [SECURITY.md](SECURITY.md).

## About this repository

- **It holds one commit a release, and a small one after it** that writes down what we compared. We develop in a private repository and copy each release here with a script. The packages are built from the tagged commit here, not from the private one.
- **It is changed on the way here:** comments that speak of the service or of documents that aren't here are rewritten, tests that need the service are left out, a few names in the tests are changed, and the test data uses made-up models. The code of the library is the same.
- **"The protocol"** in a comment is the set of calls and formats the client and the service share. The code here is complete without a description of it.
- **"The service"** is whatever answers the client. The code treats it as a party that may lie.
- **[page/tests/fixtures/README.md](page/tests/fixtures/README.md)** says where the test data comes from. All people and accounts in it are made up.

## Licence

You may use the library with BlindAPI. To check it, anyone may read the code, turn a coding agent or any other tool on it, build it from source, compare it with the published packages, and publish what they find. Other uses are not allowed. [LICENSE](LICENSE) has the exact words, and [THIRD-PARTY-NOTICES](THIRD-PARTY-NOTICES) has the licences of the code from others that it is built with.
