```text
    blindapi sign-in --backend URL           sign this device in from a browser (no password is typed here)
    blindapi sign-out
    blindapi setup [--first-only | --at-once] fetch the release, make the secret key and the keys, send them
    blindapi rest [--again]                  send what is still to send: a renewed key's keys, and the rest where they go in two uploads
    blindapi status
    blindapi step SNAPSHOT --task TEXT --vault FILE [--facts FILE] [--whole-page] [--no-submit] [--allow KINDS]
    blindapi find [TEXT] [--file FILE] [--json] [--again-by-hand]   what a text model finds in a text (Tacet; `--model heron` for entities)
    blindapi teach NAME LABELS.json                  teach a set of labels and keep it as NAME (Cascade)
    blindapi classify NAME [TEXT] [--file FILE] [--most N] [--again-by-hand]   the label of a text, of the labels taught as NAME
    blindapi embed [TEXT] [--file FILE] [--again-by-hand]   a text's vector (Amber), as JSON
    blindapi usage
    blindapi end                             end the session a command left open
```

Answers go to standard output and everything else to standard error, so an answer can
be piped. What is said on standard error is set by `--quiet` (`-q`: warnings and errors
only), `--verbose` (`-v`: also every request, its status, sizes and time) or
`$BLINDAPI_LOG` (`warn`, `info`, `debug`, `trace` or `off`); the default is `info`, the
stages of a set-up and of a session and what each command did. An error is always said.
No level says the secret key, the token, a vault value, the text sent or what came back.

Each command is for one model: `step` for `scribe`, `find` for `tacet`, `teach` and
`classify` for `cascade`, `embed` for `amber`. `--model NAME` names another (`find --model heron`), and names
the model for `setup`, which needs one where the service has several. `status` and `rest` speak for the folder: every model it is set
up for, or the one named with `--model`. A model is named without its number. The
fast one of a job is `tacet-fast`, `heron-fast` or `cascade-fast`, where the service has
it. `blindapi --help` prints this.

Nothing has to be set up by hand. The first `step`, `find`, `teach`, `classify` or `embed`
for a model this folder is not set up for runs the set-up itself and says what it is doing:
the release's files fetched, the keys made here, how much is sent, and that the device
is ready. Where a release takes its keys in two uploads the command does its work as
soon as the first has arrived, prints its answer and gives the terminal back; the rest
goes up in the background, by a process of its own that outlives the command (`status`
says how far it has got, its lines are in `rest.log` in the folder, and `rest` carries
on if it was cut off). The next command can be typed at once, which matters: a session
ends after a few minutes without a request.

The service keeps a device's keys for a limited time after their last use, and you can
delete them there. The next command then makes new ones and sends them, which takes as
long as the first set-up, and says so. It does that at most three times in 30 days for
each kind of key; after that `setup` sends them.

Nor does a key have to be renewed by hand. Under one secret key a device sends a limited
number of requests. When most of them are used, a command that has answered leaves the
next key to the same process in the background: it is made here and its keys sent while
the one in use goes on working, and then takes its place. A key that can be used no more
is renewed by the next command before it does its work, which takes as long as a first
run. `status` says when a renewal is due or under way.

`find` reads the text from the command line, from `--file`, or from standard input, and
prints a line for each thing found: its kind, where it is in the text (characters,
from..to) and the stretch itself; then a line `unchecked` for any stretch whose reply
could not be used, which is not the same as nothing found there. `--json` prints the
same as the library's own JSON. `teach` takes a JSON list of
`{"label": ..., "description": ..., "examples": [...]}` (a description, examples, or
both) and prints how many texts each label was taught with; the labels are kept in this
folder. `classify` prints the text's label, and with `--most 3` the next labels in
order, a line each. Labels are all it prints: the numbers they are decided from never
leave the library. `embed` prints one line of JSON, `{"values": [...], "step": ..., "cut_short": ..., "encoder": "..."}`:
384 whole numbers from -127 to 127, each times `step` a number of the text's vector. It
is the vector with noise added and rounded, as the library lets one leave the device,
never the exact one; the same text gives the same line again without being sent again.
`encoder` names what made it: compare no vectors that differ there.

A text whose reply could not be used is not sent again under the same key: `find`,
`classify` and `embed` give the answer they gave the first time (for `find` the same
stretches unchecked), send nothing and start no machine. A script that asks every night for
whatever has no answer yet would otherwise show the service which of its replies failed. The
text goes again by itself once the key has been changed. `--again-by-hand` sends it once
more now: that is for a person who decides that this one text is worth it, and never for a
script, since the service learns from it that its earlier reply could not be used.

Everything is kept in one folder that only its owner can read: `--home DIR`, or
`$BLINDAPI_HOME`, or `~/.blindapi`. The secret key and the account's token are in it and
are never printed; neither is any value of the vault (a step names the vault's entry).

A program that runs by itself (a server, a job, CI) can be signed with an API key made in
the app in place of a sign-in: `$BLINDAPI_API_KEY`, with the service's address in
`--backend URL` or `$BLINDAPI_BASE_URL`. It is used before the folder's sign-in and is never
printed. Its folder keeps the secret key as any other does: give it one that stays, or each
new machine makes and sends its keys again.

`sign-in` prints an address on the service and a short code. Open the address in a
browser, on this computer or any other, sign in there, enter the code and check that
the page shows the same one; this program waits meanwhile and is then signed in. It
never asks for the account's password and never sees it. Where a browser is at hand on
this computer it is opened for you (`--no-browser` leaves that to you). An account
itself is made on the service's own pages.

Where a release takes its keys in two uploads, `setup` sends the smaller first one,
says that the device is ready (another terminal can use it from then on), and goes on
to send the rest; `--first-only` stops after the first and puts the rest off until
`rest` is asked for. A rest that was cut off is carried on by the next command that has
answered, in the background, or by `rest`. `--at-once` sends every key
in one upload instead. `rest --again` tries once more after the server could not use
two rests, or the rest did not get there however often it was sent.

`SNAPSHOT` is the text of a browser snapshot (Playwright MCP's `browser_snapshot`).
`--vault` is JSON: `{"values": [["email", "me@example.com"], ["login.acme.password", "..."]],
"sites": {"acme": ["acme.example"]}}`, the values in the order the vault lists them.
`--allow` names kinds of vault value the task may use besides what its wording asks for, with
commas between them: `login`, `card`, `address`, `name`, `email`, `phone`, `birth`. The card is
used only with `--allow card`, whatever the task says.
`--facts` is JSON, `{"e1": "<the probe's result for that control>", ...}`; without it the
rules judge by the snapshot alone, which is for trying things, not for acting.
