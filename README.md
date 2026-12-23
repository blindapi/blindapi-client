# BlindAPI client: the source

This is the code that runs on your device when you use [BlindAPI](https://blindapi.ai): the Python package `blindapi`, the npm package `blindapi`, the `blindapi` command, and the Rust library all three are built on. It is public so that you don't have to take our word for what leaves your device. You, or your coding agent, can read it, build it, test it and compare it with what you installed.

To use the library, start with [python/README.md](python/README.md) or [typescript/README.md](typescript/README.md). This page is for checking it.

## What leaves your device

Everything the service needs to compute on is encrypted here first, under a secret key made here. The service also sees some things in the clear, and those are listed too.

| | |
|---|---|
| **Never sent, not even encrypted** | Your secret keys. Your vault: the names, addresses, card numbers and passwords you give Scribe to type (0.1.0a4 has an exception, in the next row). The numbers decrypted from a reply, and what was found in a text. The names of your own labels (Cascade), unless you write them into a description or an example. Whether a reply could be used, though the service can see that a device gave up a key, which happens after three that couldn't. |
| **Sent encrypted** | The form's part of a page, with its address left out, and your task in your own words. The actions Scribe proposed in the step before, with the names of the vault's entries (`$email`) and not the values, and what your browser said went wrong with them, with any saved value replaced by its name, except that 0.1.0a4 can miss one that stands at the cut-off end of a long error; the piece is sent encrypted, like the page. Fixed in the next version. (A value that the browser writes in another way than the vault has it isn't recognised, as on the page.) Which kind of login you have for this site (`username`, `email` or `none`). Texts for Tacet, Heron, Cascade and Amber, and the descriptions and examples of the labels you teach Cascade. |
| **Sent in the clear** | Your account's token. The model you use. When you sign in, open a session, send a request and end the session. How many ciphertexts each request has and how they are packed, which tells roughly how long a page or a text is. The public keys the service computes with, and their sizes and hashes; they are made from the secret key, and are meant to be public. Ids and hashes of your keys, sessions and requests, which kind of model a key is for, which encryption parameters it uses, and when it is replaced. When you sign a device in: a name for the device, which is your computer's name unless you give another (in a browser it is "a browser"), and the codes of the sign-in. As with any web request, your internet address. |

Two things to know about the vault:

- **The vault is never sent, not even encrypted,** except that in 0.1.0a4 a piece of a saved value can be left in a browser's error, as the table says. The service answers with the name of a vault entry for each field, and the device looks up the value and types it. The other exception isn't about the vault but about the page: what a site itself shows on the page is page text, and is sent encrypted. A value that stands in a field exactly as the vault has it is replaced by its name first. If the site shows it in a format of its own (a card number with spaces, "Welcome, Maya"), it is part of the page. What you write into the task yourself is sent encrypted too, as you wrote it.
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
| What the model reads is written, without the vault | [page/src/prompt.rs](page/src/prompt.rs) | `Prompt::build`, `compact` |
| A text is read and cut into windows | [text/src/lib.rs](text/src/lib.rs), [page/src/encoder.rs](page/src/encoder.rs) | `Reading::new`, `EncoderModel::cut` |
| Numbers are encrypted | [sdk/src/step.rs](sdk/src/step.rs), [sdk/src/vectors.rs](sdk/src/vectors.rs), [crypto/src/ct.rs](crypto/src/ct.rs) | `Keys::sealed`, `EncoderKeys::seal`, `Sealer::seal_parts` |
| Ciphertexts go up and the reply comes down | [sdk/src/device.rs](sdk/src/device.rs) | `Core::page`, `Core::exchange` |
| A reply is checked and opened, on the device | [crypto/src/ct.rs](crypto/src/ct.rs), [sdk/src/step.rs](sdk/src/step.rs) | `Sealer::open_reply`, `Keys::open_rows` |
| Labels become actions, and each is checked | [page/src/actions.rs](page/src/actions.rs), [page/src/rules.rs](page/src/rules.rs) | `reply`, `judge_step`, `Filled::may_press` |
| The vault's values are used | [page/src/actions.rs](page/src/actions.rs), [page/src/vault.rs](page/src/vault.rs) | `BrowserCall::of`, `Vault::resolve` |
| Secret keys are made | [crypto/src/secret.rs](crypto/src/secret.rs), [crypto/src/sample.rs](crypto/src/sample.rs) | `Secret::fresh`, `secret` |
| The public keys are made and sent | [crypto/src/keys.rs](crypto/src/keys.rs), [sdk/src/upload.rs](sdk/src/upload.rs) | `KeyMaker`, `send_bundle` |
| Keys are kept on a computer | [sdk/src/native.rs](sdk/src/native.rs) | `Folder`: `~/.blindapi`, on macOS and Linux for your user alone (0700, files 0600), not encrypted on the disk |
| Keys are kept in a browser | [typescript/src/browser.ts](typescript/src/browser.ts) | `IndexedDBStore`: encrypted under a key the browser won't export (one left by an older version is encrypted when it is next read) |
| The limits on a key | [sdk/src/tally.rs](sdk/src/tally.rs) | `PAGE_BUDGET`, `RELEASE_BUDGET`, `FAILED_REPLIES` |
| A key is replaced | [sdk/src/rotation.rs](sdk/src/rotation.rs), [sdk/src/rotation.md](sdk/src/rotation.md) | `Core::renew` |
| Which encryption parameters are accepted | [crypto/src/chain.rs](crypto/src/chain.rs) | `PINS`, `Chain::pinned` |
| Which model files are accepted | [sdk/src/model_files.rs](sdk/src/model_files.rs) | `MODEL_FILES` |
| What the logs say | [sdk/src/logs.rs](sdk/src/logs.rs) | its first comment |

The tests in `sdk/tests` run the library against a service that lies: forged replies, limits raised from outside, a wrong model, other parameters, a key change that never happened. `budget.rs`, `replies.rs`, `classes.rs` and `rotation.rs` are good ones to start with. [sdk/src/lying-server.md](sdk/src/lying-server.md) goes through what such a service can say, one answer at a time, and what each could still tell it.

## What this doesn't protect you from

- **The strength of the keys.** The main key's parameters are inside the published table for 128-bit classical security. The device also makes a helper key, which is sparser than that table covers; its size rests on the authors' own estimate, which isn't in this repository and doesn't count the newest published attacks on such keys. The limits on a key (how many requests it serves, and how many failed replies end it) were chosen by the authors, to stop a key long before a published attack that learns from replies has what it needs. No outside cryptographer has reviewed the parameters or the limits yet. The scheme is lattice-based (ring learning-with-errors), the family the post-quantum standards are built on; we claim no specific security level against quantum computers.
- **A service that computes something else.** Encryption hides your data. It doesn't prove that the answer is right. That is why the device checks every action before it touches a page, and gives up a key after three replies that fail its checks.
- **A site you shouldn't trust.** Before it presses a button, the device checks where the form and the button send. It can't stop a page's own script from reading a value as soon as it is typed, from changing the target in the press itself, or from lying to the look. And if a form names no method and has no script to send it, the browser puts what is in it, a password too, into the address of the form's own site. The device can't tell such a form from the many honest ones that a script sends, so it lets it be sent. The rules hold a page to its markup, not to its intentions, so only save details for sites you trust with them.
- **What the traffic itself says.** The service sees when requests come, how many there are and how large they are. How many pages a form takes depends on what the replies said, and the service computes the replies. A mode that is meant to give form tasks the same number and size of requests is in [sdk/src/shape.rs](sdk/src/shape.rs), with what it doesn't cover; it is off unless a program asks for it.
- **Your own device.** Whoever can read your files or run code as you can read your keys.
- **What your program does with a result.** Don't send results back to the service or let it see which requests you repeat. [sdk/src/unanswered.md](sdk/src/unanswered.md) explains why.

[SECURITY.md](SECURITY.md) says how to report a problem.

## Build it and run the tests

You need [Rust](https://rustup.rs). The libraries are fetched by version from the lock files.

```sh
cargo test --workspace --exclude blindapi-python       # the library
cd python && uv sync && uv run pytest                  # the Python package (needs uv)
cd typescript && npm ci && npm test                    # the npm package (needs Node 24)
```

These builds are made with the feature `test-only`, which lets in small made-up encryption parameters so that the tests are quick. A package for users is built without it, and `ci/check-artifacts.py` looks for the marks of a test build in a finished package.

## Compare it with what you installed

**Which commit a package comes from.** For Python, `blindapi --version` prints it, and the package's page on PyPI links to it. For npm, it is `gitHead` in `package.json` and is named in `wasm/SOURCE.md`. A release's commit has a tag here.

**What you can compare without building.** The Python files in a wheel, everything in the source distribution, and the TypeScript in the npm package's `src` are files of this repository. In the source distribution, `pyproject.toml`, `Cargo.lock` and the `Cargo.toml` files are arranged for packaging, and `README.md` is `python/README.md`.

**What you have to build.** The compiled Rust in the wheels, and the WebAssembly and JavaScript in the npm package:

```sh
git clone --branch v0.1.0a4 https://github.com/blindapi/blindapi-client && cd blindapi-client
ci/build-release.sh ../built            # everything; needs a Mac, rustup, uv and Node
shasum -a 256 ../built/*.whl ../built/*.tar.gz ../built/*.tgz
```

`ci/build-release.sh ../built npm` builds the npm package alone. The versions of the compiler and the packaging tools are fixed in the repository, and every date is the commit's, so that the same commit gives the same files.

**What we compared.** We built all six files of 0.1.0a4 and 0.1.0-alpha.2 twice from the tag `v0.1.0a4`, in two clones in different folders on one Apple silicon Mac (macOS 26.6.2, Xcode 27.2, Node 24.18.0, npm 11.16.0). The two builds are the same, byte for byte. Nobody has built them on a second machine yet. If yours differ, please tell us, with the versions you used. These are the SHA-256 of our builds:

| File | SHA-256 |
|---|---|
| `blindapi-0.1.0a4-…-macosx_11_0_arm64.whl` | `af8dd8f23ac68006dd2b999c8018df67a44d6a979ee4243a6b8abfd612b2e326` |
| `blindapi-0.1.0a4-…-macosx_10_12_x86_64.whl` | `e98ad6f8b10b256b398a0b5bd8d259caab32241ffd6eb7fe08545e60fd8ef168` |
| `blindapi-0.1.0a4-…-manylinux_2_17_aarch64.whl` | `4269b6478bbee04468965a21295ba28d95ba41279d9094baaee675c896aa39e6` |
| `blindapi-0.1.0a4-…-manylinux_2_17_x86_64.whl` | `6e7a4ecd456a99a4e9057cc64f79438212be22242e0e6a9cc86cb3dc1353b12d` |
| `blindapi-0.1.0a4.tar.gz` | `53927bf7423ead41008ea857f980abb142cc4ad2be0b482944efe7e4db23ac18` |
| `blindapi-0.1.0-alpha.2.tgz` | `27b11b625523ad76fe9f0dbe6839764c6cccd4f359a8b06c2355cbd3aa3ac44c` |

## Check it with your coding agent

Clone this repository, open your coding agent in it, and paste this:

```text
You are auditing the source code in this repository: the client library of BlindAPI, a service that runs models on encrypted data. The company says that your user's saved details (the "vault"), page text, texts and secret keys never leave the device in a form the service can read. Don't trust that, the README or the comments. Try to prove it wrong from the code.

1. List every place where data can leave the device: every network request, and also subprocesses, logs, files outside the key folder, and browser calls. For each: the file and function, what bytes go out, to which address and who chose that address, and what kind of thing they are: readable private data, private data that is encrypted, public keys (made from the secret key by design), or data about the request (sizes, counts, times, names).
2. For each request body, trace back to where its bytes come from. Try to find a path by which a vault value, page text, a text given to a model, a secret key, a decrypted reply or anything computed from one goes out unencrypted. Error paths, retries, logging, key renewal and the Python and TypeScript layers count too.
3. Check separately whether vault values are sent at all, even encrypted. Say on what that depends: the code alone, or something the service, the page or the task's own words can change.
4. Assume the service lies. For each thing it sends (release description, encryption parameters, model file, links, replies, error texts, limits), say what the code checks and what a lying service could still learn or cause, including from the number, size and timing of requests.
5. Check that encryption uses fresh system randomness each time, that no made-up or test parameters can be used in a build for users (the feature `test-only`), and that the limits on a key can't be changed by the service.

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
