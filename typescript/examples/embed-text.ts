import { BlindAPI } from 'blindapi';

// The logger shows what the client is doing as it works. Without one it says nothing.
// This device is signed in already: client.signIn(), or the blindapi command's sign-in.
const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console });
// Each text is encrypted on this device before it is sent, and its reply is opened here.
const first = await client.amber.embed('Why is there an extra charge on my card?');
const second = await client.amber.embed('The courier says my package was delivered but nothing came.');
// Done: end the session. An open session keeps a machine running.
await client.close();

if (!first || !second) {
  // A reply could not be used. Asking again gives the same answer.
  console.log('no embedding for one of the texts');
} else {
  // How close the two are in meaning. Keep the vectors where you would keep the texts: they
  // say about as much.
  const other = second.vector;
  console.log(first.vector.reduce((sum, value, at) => sum + value * other[at]!, 0).toFixed(2));
}
