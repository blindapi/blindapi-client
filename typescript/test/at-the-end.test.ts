// What a Node program does at its end while the rest of a device's keys goes up: an upload a
// caller waits for is the caller's, and the program goes on when it is through; one nobody
// waits for is stopped at its next request where nobody asked to see it, and stayed for where
// somebody did. Nothing ends the program: every line after an await, its `finally` and its
// `beforeExit` run. Each part of the rest goes over a real connection to a server of this
// test's that takes its time, as an upload holds a connection while it goes.

import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import http from 'node:http';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { promisify } from 'node:util';

import { PACKAGE, programFile } from './support.ts';

const run = promisify(execFile);

let server: http.Server;
let slow = '';

before(async () => {
  server = http.createServer((_asked, answer) => void setTimeout(() => answer.end('ok'), 700));
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  slow = `http://127.0.0.1:${(server.address() as { port: number }).port}/`;
});

after(() => {
  server.closeAllConnections();
  server.close();
});

/** A client on a service in memory whose second upload takes its time, counting its parts.
 * `more` is more of its options; `ends` false makes every end of a session fail, and
 * `'unreachable'` puts the service out of reach for everything about a session once one is open. */
const client = (name: string, progress: boolean, more = '', ends: boolean | 'unreachable' = true) => `
const service${name} = new FakeService(params, firstParams, model);
let parts${name} = 0;
const ${name} = new BlindAPI({
  baseUrl: service${name}.base, token: 'a-test-token-c41f9e0b72', store: new MemoryStore(), logger: console, progress: ${progress}, ${more}
  fetch: async (input, init) => {
    if (/blobs.rest/.test(String(input))) {
      parts${name} += 1;
      await (await fetch(${JSON.stringify(slow)})).text();
    }
    if (${ends === false} && String(input).includes('/sessions/') && String(input).endsWith('/end/')) return new Response('{"code": "server_error", "detail": "made up"}', { status: 500 });
    if (${ends === 'unreachable'} && String(input).includes('/sessions/') && (init?.method ?? 'GET') !== 'POST') throw new TypeError('fetch failed');
    return service${name}.fetch(input, init);
  },
});
process.on('beforeExit', () => console.log('PARTS ${name}', parts${name}));`;

/** A program of `clients` that does `body`, with what shows that it ran to its end. */
async function ending(body: string, clients: [string, boolean, string?, (boolean | 'unreachable')?][] = [['one', false]]): Promise<{ said: string; parts: Record<string, number> }> {
  const source = `import fs from 'node:fs';
import { BlindAPI, MemoryStore } from 'blindapi';
import { FakeService } from '../fake-service.ts';

const root = ${JSON.stringify(path.resolve(PACKAGE, '..'))};
const params = fs.readFileSync(root + '/e2e/params.txt', 'utf8');
const firstParams = fs.readFileSync(root + '/e2e/first-params.txt', 'utf8');
const model = fs.readFileSync(root + '/page/tests/fixtures/client-model.bin');
${clients.map(([name, progress, more, ends]) => client(name, progress, more, ends)).join('\n')}
process.on('beforeExit', () => console.log('BEFORE EXIT'));
try {
${body}
} finally {
  console.log('FINALLY');
}
`;
  const env = { ...process.env, NODE_TEST_CONTEXT: undefined, BLINDAPI_PROGRESS: undefined };
  const { stdout, stderr } = await run(process.execPath, [programFile(source)], { env, timeout: 120_000 });
  const parts = Object.fromEntries([...stdout.matchAll(/^PARTS (\w+) (\d+)$/gm)].map(([, name, count]) => [name!, Number(count)]));
  assert.match(stdout, /^FINALLY$/m, stdout);
  assert.match(stdout, /^BEFORE EXIT$/m, stdout);
  // (A logger's warnings go to standard error, after what the program printed.)
  return { said: `${stdout}\n${stderr}`, parts };
}

const CUT_SHORT = /^blindapi\.setup: This device's keys were still uploading when the program ended\./m;

test('a program that waits for the rest of its keys goes on once they are there', async () => {
  const waited = await ending(`await one.device.setUp({ models: ['scribe'], rest: 'wait' });
console.log('AFTER WAIT');`);
  assert.match(waited.said, /^AFTER WAIT$/m);
  assert.ok(waited.parts.one! > 1, 'the rest goes up in more than one part, so that a stop would show');
  const sent = await ending(`await one.device.setUp({ models: ['scribe'], rest: 'later' });
console.log('AFTER SEND', (await one.device.sendRest()).outcome);`);
  assert.match(sent.said, /^AFTER SEND arrived$/m);
  const read = await ending(`await one.device.setUp({ models: ['scribe'] });
const rest = one.device.rest!;
console.log('AFTER REST', (await rest).outcome);`);
  assert.match(read.said, /^AFTER REST arrived$/m);
  for (const { said, parts } of [waited, sent, read]) {
    assert.equal(parts.one, waited.parts.one, said);
    assert.doesNotMatch(said, CUT_SHORT);
  }
});

test('a program whose other work is not over is not taken for one at its end', async () => {
  const { said } = await ending(`await one.device.setUp({ models: ['scribe'] });
await (await fetch(${JSON.stringify(slow)})).text();
await (await fetch(${JSON.stringify(slow)})).text();
console.log('AFTER FETCH');`);
  assert.match(said, /^AFTER FETCH$/m);
});

test('an upload nobody waits for or watches is stopped at the end, and the program ends by itself', async () => {
  const full = (await ending(`await one.device.setUp({ models: ['scribe'], rest: 'wait' });`)).parts.one!;
  const { said, parts } = await ending(`await one.device.setUp({ models: ['scribe'] });
console.log('SET UP');`);
  assert.match(said, /^SET UP$/m);
  assert.ok(parts.one! < full, said);
  assert.equal([...said.matchAll(new RegExp(CUT_SHORT, 'gm'))].length, 1, said);
});

test('beside an upload that is watched, one that is not is stopped all the same', async () => {
  const { said, parts } = await ending(
    `await Promise.all([seen.device.setUp({ models: ['scribe'] }), unseen.device.setUp({ models: ['scribe'] })]);
console.log('SET UP');`,
    [
      ['seen', true],
      ['unseen', false],
    ],
  );
  assert.match(said, /^SET UP$/m);
  assert.ok(parts.unseen! < parts.seen!, said);
  assert.equal([...said.matchAll(/^blindapi\.session: The session has ended\. /gm)].length, 1, said);
  assert.equal([...said.matchAll(new RegExp(CUT_SHORT, 'gm'))].length, 1, said);
});

test('a program that waits for the rest keeps its session meanwhile, and one in line behind a wait stops nothing', async () => {
  const kept = await ending(`await one.device.setUp({ models: ['scribe'] });
const before = await one.scribe.session();
const rest = one.device.rest!;
console.log('AFTER REST', (await rest).outcome);
console.log('SAME SESSION', (await one.sessions.current())?.id === before.id);`);
  assert.match(kept.said, /^AFTER REST arrived$/m);
  assert.match(kept.said, /^SAME SESSION true$/m);
  // An upload nobody waits for, in line behind one somebody does: it stops nothing of the other.
  const queued = await ending(`await one.device.setUp({ models: ['scribe'], rest: 'later' });
const sending = one.device.sendRest();
const again = one.device.setUp({ models: ['scribe'] });
console.log('AFTER SEND', (await sending).outcome);
await again;`);
  assert.match(queued.said, /^AFTER SEND arrived$/m);
  assert.doesNotMatch(queued.said, CUT_SHORT);
});

test('a client that leaves its session open has its upload looked after all the same', async () => {
  const full = (await ending(`await one.device.setUp({ models: ['scribe'], rest: 'wait' });`)).parts.one!;
  const { said, parts } = await ending(`await one.device.setUp({ models: ['scribe'] });
console.log('SET UP');`, [['one', false, 'leaveSessionAtExit: true,']]);
  assert.match(said, /^SET UP$/m);
  assert.ok(parts.one! < full, said);
  assert.match(said, CUT_SHORT);
});

test('a session whose end fails is never said to have ended, and the program still ends', async () => {
  const { said } = await ending(`await one.device.setUp({ models: ['scribe'] });
await one.scribe.session();
console.log('SET UP');`, [['one', true, '', false]]);
  assert.match(said, /^SET UP$/m);
  assert.doesNotMatch(said, /blindapi\.session: The session has ended/);
  assert.equal([...said.matchAll(/the session was not ended with the program/g)].length, 1, said);
});

test('a program that ends with the service out of reach says so in one line, where it logs', async () => {
  const { said } = await ending(`await one.device.setUp({ models: ['scribe'] });
await one.scribe.session();
console.log('SET UP');`, [['one', false, 'logLevel: \'warn\',', 'unreachable']]);
  const lines = said.split('\n').filter((line) => line.startsWith('blindapi.'));
  assert.equal(lines.length, 1, said);
  assert.match(lines[0]!, /^blindapi\.session: the session was not ended with the program \(.*\): one left alone ends after a few idle minutes$/);
});
