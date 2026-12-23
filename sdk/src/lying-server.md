# What a lying server can learn or bring about

This is the authors' own analysis, and no outside reviewer has checked it.

A device seals a text or a page and sends it to a server that is not to know what is in it. The server never decrypts anything. What it can do is lie: in every answer the device reads before it seals something or decides to send it, and in every file it hands out. This page goes through those answers one by one and says what each can do to the number, the size, the time or the contents of what is sent. "Held" is a rule of this library that no server can turn off. "Open" is what is left, with its bound.

## The client model file

It says how a text becomes tokens and rows, so a file of the server's choosing could make the number of ciphertexts depend on a word, or have no usable row for one so that nothing is sent. **Held:** a device reads only the files whose SHA-256 this library carries, a release each (`model_files.rs`). Any other is refused before it is fetched. That settles everything in the file at once: the tokenizer, the table of rows, the tokens a ciphertext holds, the window, the context and the filler of a text's windows, the labels and their decoding, the scales, and the range that counts as a reply.

Two rules hold beside the table, whoever made a file:

- No value of the vault is in what is sent (`page/src/prompt.rs`). The prompt is made from the task, the page and the names of keys, and no text with a value in it exists. A file that asks for one is refused. Words a browser's error repeats have the key's name in the place of the value. What a page itself shows is part of the page, and is sealed with it as the page has it.
- A file is read only if every token of its tokenizer has a row and every number in it is one a ciphertext can hold (`page/src/model.rs`, `page/src/encoder.rs`). A text cannot be one the device finds out about too late.

`page/tests/lying_file.rs` holds files to both of these. `tests/model_files.rs` has a server that lies about the file at a set-up, under an open session, at a key's renewal and about the file a device already has, for every model.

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

## Links

The service names the addresses that ciphertexts, keys and files go to and come from. **Held:** only addresses with HTTPS, or on this machine where the service itself is; no redirect is followed; the account's token is never sent to one. **Open:** a server can name any HTTPS address, so it can make a device send a ciphertext or fetch some bytes there. What goes is what the server is sent anyway.

## The session and its news

- **State:** it says when the wait for a session is over, and how. A state the library does not know is one on the way. **Held:** the wait has an end whatever the service answers, an hour at the most, and in WebAssembly, which has no clock, a number of answers (`device.rs`, `SESSION_SECONDS` and the two after it).
- **Reason:** one of a short list, by which the caller gets one error or another: a shortage of capacity is `Error::Capacity`, everything else `Error::Server`. A reason that is not in the list is "something went wrong on our side".
- **Estimate and plan:** times and words for a person, and nothing else depends on them. An estimate below nothing or above a day is not shown.
- **Words.** What is said of a session is the library's own. A refusal with a code the library does not know, and an answer it cannot read, are shown with the service's own words, without control characters.
- **The release a session is with:** a device goes on only to a later number of the same model, and only with a file from the table.
- **A session or a request that ends or fails:** the device says so to its caller and sends no text and no page again by itself, with one exception: a request that met a change of key goes once more under the next key. What decides that is the device's own note that it asked for the change, never the server's word. The second request is as long as the first.

## A page's or a text's answer

- **What it decrypts to is the server's to choose.** A reply has to have the shape and the scale of the chain and numbers in the model's range, and a server can make one that has. It can so choose the labels, spans or actions a device comes to. The rules (`page/src/rules.rs`) bound what an action may do. **Open:** what a caller does with a result where others see it.
- **How many pages a form's task sends, and when, follows from the replies.** Open, and bounded: at most 8 pages a task unless the caller says otherwise, and the time between them.
- **Whether a reply opened is never said.** After three that did not, the key is changed, which the server sees. So it can learn which three requests of a key failed, after which that key is not used again (`tally.rs`).
- **A text whose reply could not be used is not sent again under the same key** (`unanswered.md`), and a text Amber has embedded before is answered from the device. A server that is waiting for one of them sees nothing, which it cannot tell from a caller who did not ask.

## What is always seen

Which account calls, when, for which model, and how many ciphertexts: a page's or a text's length to the nearest 64 tokens or so. That is the protocol's and not a lie's.
