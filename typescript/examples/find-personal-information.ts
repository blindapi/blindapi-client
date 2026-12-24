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

for (const span of found.spans) console.log(span.label, text.slice(span.start, span.end));
// A stretch that could not be checked is listed. It is never the same as nothing found.
for (const stretch of found.unchecked) console.log('not checked:', stretch.start, stretch.end);
// Every finding replaced by its kind, and anything unchecked by [unchecked].
console.log(found.redacted);
