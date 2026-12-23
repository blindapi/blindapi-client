import { BlindAPI } from 'blindapi';

const text = "Zoë Müller-Lüdenscheidt moved from Zürich to São Paulo to work for Embraer.";

// The logger shows what the client is doing as it works. Without one it says nothing.
// This device is signed in already: client.signIn(), or the blindapi command's sign-in.
const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console });
// The text is encrypted on this device before it is sent, and the replies are opened here.
const found = await client.heron.find(text);
// Done: end the session. An open session keeps a machine running.
await client.close();

// Each span is an entity. Its label is an EntityType, one of ENTITY_TYPES.
for (const entity of found.spans) console.log(entity.label, text.slice(entity.start, entity.end));
// A stretch that could not be checked may hold entities: it is listed, never left out.
for (const stretch of found.unchecked) console.log('not checked:', stretch.start, stretch.end);
