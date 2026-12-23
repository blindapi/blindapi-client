// Finding personal information in a text, in a web page. The page has:
//
//     <a id="sign-in" target="_blank"></a>
//     <textarea id="text"></textarea>
//     <button id="check">Check</button> <button id="done">Done</button>
//     <pre id="result"></pre>

import { BlindAPI } from 'blindapi';

const signIn = document.querySelector<HTMLAnchorElement>('#sign-in')!;
const text = document.querySelector<HTMLTextAreaElement>('#text')!;
const result = document.querySelector<HTMLElement>('#result')!;

// The logger shows what the client is doing as it works. Without one it says nothing.
// The device keeps its secret key in this site's own storage, sealed. It never leaves it.
const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console });

document.querySelector('#check')!.addEventListener('click', async () => {
  // Once per device: an address to open and a code to compare. No password is typed here.
  if (!(await client.isSignedIn())) {
    await client.signIn({
      onOffer: (offer) => {
        signIn.href = offer.addressWithCode ?? offer.address;
        signIn.textContent = `Sign in, and allow this page if you are shown the code ${offer.code}`;
      },
    });
    signIn.textContent = '';
  }
  // The first request sets this device up, once. The log says what it is doing meanwhile.
  // The text is encrypted in this page before it is sent, and the reply is opened here.
  const found = await client.tacet.find(text.value);
  // Every finding replaced by its kind, and anything unchecked by [unchecked].
  result.textContent = found.redacted;
});

// End the session when the work is done. An open session keeps a machine running.
document.querySelector('#done')!.addEventListener('click', () => client.close());
