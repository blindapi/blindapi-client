import { BlindAPI } from 'blindapi';

// The logger shows what the client is doing as it works. Without one it says nothing.
// This device is signed in already: client.signIn(), or the blindapi command's sign-in.
const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console });

// Teach your own labels once: a sentence that describes each and, if you have them,
// examples. They are kept on this device under the name you give them.
if ((await client.cascade.labels('support')) === undefined) {
  const taught = await client.cascade.teach('support', [
    {
      label: 'billing',
      description: 'Questions about invoices, charges, refunds and payment methods.',
      examples: ['I was charged twice for my subscription this month.'],
    },
    {
      label: 'shipping',
      description: 'Questions about delivery times, tracking numbers and lost parcels.',
      examples: ['My parcel has been stuck in transit for a week.'],
    },
    {
      label: 'account',
      description: 'Questions about signing in, passwords and profile settings.',
      examples: ['I forgot my password and the reset email never arrives.'],
    },
  ]);
  // The labels are kept on this device as "support". Check that they were.
  if (!taught.kept) console.error('the labels could not be taught this time');
}

// Then sort any text. It is encrypted here before it is sent, and the reply is opened here.
const sorted = await client.cascade.classify('support', 'Why is there an extra charge on my card?', { most: 3 });
// Done: end the session. An open session keeps a machine running.
await client.close();

if (sorted === undefined) {
  // The reply could not be used. Asking again gives the same answer.
  console.log('no label');
} else {
  // Labels, best first. No score comes back.
  console.log(sorted.label, ...sorted.next);
}
