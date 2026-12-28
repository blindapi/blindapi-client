# What a lying server can learn or bring about

This is the authors' own analysis, and no outside reviewer has checked it.

A device seals a text or a page and sends it to a server that is not to know what is in it. The server never decrypts anything. What it can do is lie: in every answer the device reads before it seals something or decides to send it, and in every file it hands out. This page goes through those answers one by one and says what each can do to the number, the size, the time or the contents of what is sent. "Held" is a rule of this library that no server can turn off. "Open" is what is left, with its bound.

## The client model file

It says how a text becomes tokens and rows, so a file of the server's choosing could make the number of ciphertexts depend on a word, or have no usable row for one so that nothing is sent. **Held:** a device reads only the files whose SHA-256 this library carries, a release each (`model_files.rs`). Any other is refused before it is fetched. That settles everything in the file at once: the tokenizer, the table of rows, the tokens a ciphertext holds, the window, the context and the filler of a text's windows, the labels and their decoding, the scales, and the range that counts as a reply.

Two rules hold beside the table, whoever made a file:

- The prompt is made from the task, the page and the names of the vault's entries (`page/src/prompt.rs`). A file that asks for their values is refused. What a page itself shows is part of the page, and what a caller writes into the task is part of the task.
- A file is read only if every token of its tokenizer has a row and every number in it is one a ciphertext can hold (`page/src/model.rs`, `page/src/encoder.rs`). A text cannot be one the device finds out about too late.

`page/tests/lying_file.rs` has files that break both. `tests/model_files.rs` has a server that lies about the file at a set-up, under an open session, at a key's renewal and about the file a device already has, for every model. The nine files of the table were read token by token before they were put there.

## The release

| What the server says | What it could do | |
|---|---|---|
| the name, the model, the class | another model's rules for a text | Held: the model is the one that was asked for, the class is the library's (`class.rs`), and the name has to be in the table. |
| `params.txt`, and the shorter one that goes first | weak parameters | Held: only files the library carries by their hash. |
| `limits.page_ciphertexts` | A page of more ciphertexts than this is refused on the device after a session was asked for, so the server learns that the page is longer than its limit. | Open. It would otherwise have seen the exact number. For Cascade and Amber the limit says how many windows go in one request; their number stays the same. |
| `limits.bundle_bytes` | A set-up is refused. | Nothing of a text. |
| `limits.wait_seconds` | how long a device waits in one call, at most a minute | Nothing of a text: the same whatever is sent. |
| sizes, `limits.page_bytes`, `ciphertext_bytes` | A file of another size than stated is refused. | Nothing of a text. |

## The keys' bundle

The parts, their size and number, which ones have arrived, whether a bundle stands by, whether the service still has it: all of it is about public keys, which are the same whatever texts there are. A server can make a device upload them again, cut them into many parts, or never take them. That costs time and traffic and says nothing. A device makes no key from another key and never two bundles from one set of seeds, whatever it is told.

It can also say that it has no keys of this device any more, which is true after a while: it keeps them for a limited time, and their owner can delete them. The device then makes a new secret key and sends that one's keys by itself. **Held:** the old key seals nothing more and its count is not set back; a device begins this by itself at most three times in 30 days for a kind of key, whether the server says that the keys are gone or that it needs others, loses what it was sent, or says that nothing arrived or the same part many times, by its own note and clock, and then sends none for these reasons until somebody runs the set-up (`gone.rs`, `tests/keys_gone.rs`). The second upload of a bundle has a bound in its own note: three begun, and three times its size in all (`upload.rs`, `tests/two_parts.rs`). The limits on size hold when programs of one device don't overlap. Where two send the second upload at the same moment, one can write its count over the other's, and a server that loses their answers each time can have it sent again for as long as they overlap. **Open:** those three uploads, each of twice the keys' size at the most with what is sent again after a cut, the first upload, one for each set-up that somebody runs, and the renewals by the device's own count, which have no limit in number. One of those comes after every three replies that do not pass the device's checks: a server that sends nothing else has the device make and send a new key's keys after every third request, for as long as somebody goes on asking. What they carry is public keys of a secret key that was used for nothing.

## Links

The service names the addresses that ciphertexts, keys and files go to and come from. **Held:** only addresses with HTTPS, or on this machine where the service itself is; no redirect is followed; the account's token is never sent to one. **Open:** a server can name any HTTPS address, so it can make a device send a ciphertext or fetch some bytes there. What goes is what the server is sent anyway.

## The session and its news

- **State:** it says when the wait for a session is over, and how. A state the library does not know is one on the way. **Held:** the wait has an end whatever the service answers, an hour at the most, and where the library has no clock, a number of answers (`device.rs`, `SESSION_SECONDS` and the two after it).
- **Reason:** one of a short list, by which the caller gets one error or another: a shortage of capacity is `Error::Capacity`, everything else `Error::Server`. A reason that is not in the list is "something went wrong on our side".
- **Estimate and plan:** times and words for a person, and nothing else depends on them. An estimate below nothing or above a day is not shown.
- **Words.** What is said of a session is the library's own. A refusal with a code the library does not know, and an answer it cannot read, are shown with the service's own words, without control characters.
- **The release a session is with:** a device goes on only to a later number of the same model, and only with a file from the table.
- **The bundle a session is on, and its id:** an account may have other devices' sessions open beside this one's, and a session a device takes for its own is one it seals pages for, counts them under its key for, and ends. **Held:** every answer about a session, from every call that brings one (opening, looking for the open one, the wait, following, the look before each page, ending), goes through one check (`bound.rs`): it names this device's own bundle, and where the session was asked after by its id, it is about that id. One that names another bundle, or none, or another session, is used for nothing: no page, no count, no end. That this device's keys are in service says nothing of whose session it is. One answer that names no bundle is taken, and only told to the caller: that the session asked after is over (the service names none once the keys are gone). `tests/several_devices.rs` feeds every such call a wrong answer.
- **A session or a request that ends or fails:** the device says so to its caller and sends no text and no page again by itself, with one exception: a request that met a change of key goes once more under the next key. What decides that is the device's own note that it asked for the change, never the server's word. The second request is as long as the first.

## A page's or a text's answer

- **What it decrypts to is the server's to choose.** A reply has to have the shape and the scale of the chain and numbers in the model's range, and a server can make one that has. It can so choose the labels, spans or actions a device comes to. The rules (`page/src/rules.rs`) bound what an action may do. **Open:** what a caller does with a result where others see it.
- **How many pages a form's task sends, and when, follows from the replies.** Open, and bounded: at most 8 pages a task unless the caller says otherwise, and the time between them.
- **Whether a reply opened is never said.** After three that did not, the key is changed, which the server sees. So it can learn which three requests of a key failed, after which that key is not used again (`tally.rs`).
- **A text whose reply could not be used is not sent again by the library under the same key, unless a person asks for it by a call made for that** (`unanswered.md`), and a text Amber has embedded before is answered from the device. A server that is waiting for one of them sees nothing, which it cannot tell from a caller who did not ask.

## What is always seen

Which account calls, when, for which model, and how many ciphertexts: a page's or a text's length to the nearest 64 tokens or so. That is the protocol's and not a lie's.
