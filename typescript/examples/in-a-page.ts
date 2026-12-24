// Finding personal information in a text, in a web page. The page has:
//
//     <a id="sign-in" target="_blank"></a>
//     <textarea id="text"></textarea>
//     <button id="check">Check</button> <button id="done">Done</button>
//     <p id="status"></p>
//     <pre id="result"></pre>

import { BlindAPI, describeProgress } from 'blindapi';

const signIn = document.querySelector<HTMLAnchorElement>('#sign-in')!;
const text = document.querySelector<HTMLTextAreaElement>('#text')!;
const status = document.querySelector<HTMLElement>('#status')!;
const result = document.querySelector<HTMLElement>('#result')!;

// The device keeps its secret key in this site's own storage, sealed. It never leaves it.
const client = new BlindAPI({
  baseUrl: 'https://api.example',
  // The first request sets this device up, and a session may wait: the page says how far it is.
  onSetUp: (progress) => (status.textContent = describeProgress(progress)),
  onSession: (session) => (status.textContent = session.describe()),
});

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
  // The text is encrypted in this page before it is sent, and the reply is opened here.
  const found = await client.tacet.find(text.value);
  // Every finding replaced by its kind, and anything unchecked by [unchecked].
  result.textContent = found.redacted;
});

// End the session when the work is done. An open session keeps a machine running.
document.querySelector('#done')!.addEventListener('click', () => client.close());
