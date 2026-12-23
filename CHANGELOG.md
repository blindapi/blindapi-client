# Changes

## 0.1.0a4 (Python), 0.1.0-alpha.2 (npm)

**What a program has to change**

- **The card is used only where the program allows it.** Scribe no longer takes leave to use a saved card from the words of a task. Pass `allow=["card"]` with the task (`--allow card` for the `blindapi` command). Without it the card's fields are not filled, and the result says why.
- **A program that makes a step's calls itself looks at a button once more before it presses it.** A call of a step says whether to (`look_again`, `lookAgain`), and `task.press_refused(call, look)` (`task.pressRefused`) says why not, if it must not be pressed. `run` does it by itself.
- **What a session says of itself is shorter.** Its states are `queued`, `starting`, `ready`, `ended` and `failed`; its `reason` is one of a short list; `estimate` is a number of seconds. Its `step`, `progress`, `detail`, `chain` and `restart` are gone, and so are a page's `failure` and `failure_detail` and the call `on_whole_keys`. A page's and the usage's computing time is `compute_seconds` (`computeSeconds`), where the service says it.

**What is safer**

- The library reads only the model files it carries by their hash. A model that is not among them needs a newer version of the library, which says so.
- No value of the vault is ever in the text that is encrypted and sent.
- Scribe checks where a form goes before it presses a button, and looks again just before the press. This is a check of the page's own markup: a page's script can do what it likes with what is typed into it.
- The wait for a session has an end, whatever the service answers: an hour at the most.
- Links are followed over HTTPS only, unless the service itself is on your own machine.

**New**

- The source of the client is public. Each package names the commit it was built from, and the npm package holds its source.
- `CapacityError`: the service had no capacity for a session.
- A text whose reply could not be used is not sent again under the same key; a call for doing so by hand is named as that (`find_again_by_hand`, `classify_again_by_hand`; `findAgainByHand`, `classifyAgainByHand`).
- A newer release of a model on the same encryption settings is taken with the next session, with no new keys.
- The lines you read while waiting are shorter, and a shortage of machines is said as what it is.

**Fixed**

- Python: a program that made its client inside a function could end and leave its session open until the service ended it. The session is now ended when the program exits, wherever the client was made. On 0.1.0a3 and earlier, use `with BlindAPI(...) as client:` or call `client.close()`.
- A program that ends while its keys are still being sent ends its session first and then finishes sending them. An upload that was cut off is taken up again by the next program that asks for anything.
- `client.scribe.run` reads the page before it asks for a session, so a closed page fails at once and opens no session.
- Python: a request that fell into a connection the service had just closed no longer fails.
