import { BlindAPI, Vault } from 'blindapi';
import { PlaywrightBrowser } from 'blindapi/playwright';
import { chromium } from 'playwright';

// The logger shows what the client is doing as it works. Without one it says nothing.
// This device is signed in already: client.signIn(), or the blindapi command's sign-in.
const client = new BlindAPI({ baseUrl: 'https://api.example', logger: console });
const vault = new Vault(
  {
    'login.parcelly.email': 'maya.okafor@example.com',
    'login.parcelly.password': process.env.PARCELLY_PASSWORD!,
  },
  { sites: { parcelly: ['parcelly.example'] } },
);

const browser = await chromium.launch();
const page = await browser.newPage();
await page.goto('https://parcelly.example/signin');
const result = await client.scribe.run(new PlaywrightBrowser(page), 'Sign in to my Parcelly account.', vault);
await browser.close();

console.log(result.stop.reason);
for (const refused of result.heldBack) console.log('held back:', refused.action, '-', refused.why);
