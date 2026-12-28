// What a person at a terminal sees, in Node: a program with the package at a pseudo-terminal of
// this test's (`at-a-terminal.py`), and the same program where nobody looks. The frames are the
// Rust library's; held here is that they are drawn while a call runs and at no other time, and
// that the terminal is left as it was.

import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import path from 'node:path';
import { test } from 'node:test';
import { promisify } from 'node:util';

import { PACKAGE, programFile } from './support.ts';

const run = promisify(execFile);

/** A program with a service in memory that takes its time over sessions and pages. */
const START = `
import fs from 'node:fs';
import { BlindAPI, MemoryStore, Vault } from 'blindapi';
import { FakeService } from '../fake-service.ts';
import { answering, fixturePages } from '../support.ts';

const root = ${JSON.stringify(path.resolve(PACKAGE, '..'))};
const params = fs.readFileSync(root + '/e2e/params.txt', 'utf8');
const service = new FakeService(params, undefined, fs.readFileSync(root + '/page/tests/fixtures/client-model.bin'));
const store = new MemoryStore();
const slow: typeof fetch = async (input, init) => {
  if (/sessions|pages/.test(String(input))) await new Promise((resolve) => setTimeout(resolve, 400));
  return service.fetch(input, init);
};
const client = new BlindAPI({ baseUrl: service.base, token: 'a-test-token-c41f9e0b72', store, fetch: slow, ...JSON.parse(process.env.OPTIONS ?? '{}') });
`;

interface Ended {
  written: string;
  code: number;
  same: boolean;
  left: unknown[];
}

/** A program at a terminal of its own, which asks for the display unless `env` says otherwise. */
async function atATerminal(source: string, script: [string, string][] = [], env: Record<string, string | undefined> = {}, prompt = false, columns = prompt ? 200 : 80): Promise<Ended> {
  // (Without its history: Node 26's own prompt doesn't end at `.exit` where it keeps one and
  // something is still to do. And a test writes nothing into the history of whoever runs it.)
  const clean = { ...process.env, NODE_REPL_HISTORY: '', TERM: 'xterm-256color', CI: undefined, NO_COLOR: undefined, BLINDAPI_PROGRESS: '1', NODE_TEST_CONTEXT: undefined, ...env };
  const words = [path.join(PACKAGE, 'test/at-a-terminal.py'), String(columns), JSON.stringify(script), process.execPath, ...(prompt ? ['--import', programFile(source), '-i'] : [programFile(START + source)])];
  return JSON.parse((await run('python3', words, { env: clean as NodeJS.ProcessEnv, timeout: 30_000 })).stdout) as Ended;
}

/** The lines on the screen once all of this was written: text, the cursor up, and erasing. */
function screen(written: string): string[] {
  const rows: string[] = [''];
  let [row, column] = [0, 0];
  for (const [, code, end, other] of written.matchAll(/\x1b\[([?\d;]*)([a-zA-Z])|([^])/g)) {
    rows[row] ??= '';
    if (end === 'A') row -= Number(code);
    else if (end === 'G') column = Number(code) - 1;
    else if (end === 'K') rows[row] = rows[row]!.slice(0, column);
    else if (end === 'J') rows.splice(row + 1), (rows[row] = rows[row]!.slice(0, column));
    else if (end !== undefined) assert.ok(end === 'm' || /^\?(25|2026)$/.test(code!), `${code}${end}`);
    else if (other === '\r') column = 0;
    else if (other === '\b') column -= 1;
    else if (other === '\n') row += 1;
    else {
      rows[row] = rows[row]!.slice(0, column).padEnd(column) + other + rows[row]!.slice(column + 1);
      column += 1;
    }
  }
  return rows.map((line) => line.trimEnd()).filter(Boolean);
}

const REQUEST = `
const page = fixturePages().get('signin-5-0')!;
await answering(service, store, [page], params);
const vault = new Vault(page.vault, { sites: { [page.site]: ['127.0.0.1'] } });
const step = await client.scribe.task(page.task, vault, { wholePage: true }).step(page.snapshot, { facts: page.facts });
console.log('RESULT', step.kind);
await new Promise((resolve) => setTimeout(resolve, 400));
console.log('AFTER');
`;

test('a request at a terminal shows its steps while it runs, and leaves what is done', async () => {
  const { written, code, same } = await atATerminal(REQUEST);
  assert.ok(code === 0 && same, written);
  // Seen on its way, in colour, and the cursor is on at the end.
  assert.ok(written.includes('Reading the page') && written.includes('\x1b[36;100m'), written);
  assert.equal(written.lastIndexOf('\x1b[?25h') > written.lastIndexOf('\x1b[?25l'), true);
  const shown = screen(written);
  assert.match(shown.at(-3)!, /^ {2}✓ Page read +\d+s$/);
  assert.deepEqual(shown.slice(-2), ['RESULT act', 'AFTER']);
  // Nothing was drawn once the call had returned.
  assert.ok(!written.slice(written.indexOf('RESULT')).includes('\x1b['));
});

test('nothing is drawn unless it is asked for, and the argument goes before the variable', async () => {
  // Not asked for, turned off, or turned off by the argument where the variable asks for it.
  const silent: Record<string, string | undefined>[] = [{ BLINDAPI_PROGRESS: undefined }, { BLINDAPI_PROGRESS: '0' }, { OPTIONS: '{"progress": false}' }];
  for (const env of silent) {
    const { written, code } = await atATerminal(REQUEST, [], env);
    assert.ok(code === 0 && written.includes('RESULT act') && !written.includes('\x1b'), `${JSON.stringify(env)}: ${written}`);
  }
  // Asked for, it is drawn beside a logger, and beside a program that hears the stages itself.
  const silently = ['debug', 'info', 'warn', 'error'].map((level) => `${level}: () => undefined`).join();
  for (const own of [`logger: { ${silently} }`, 'onSession: () => undefined']) {
    for (const [env, drawn] of [[{ BLINDAPI_PROGRESS: undefined }, false], [{}, true]] as const) {
      const { written, code } = await atATerminal(REQUEST.replaceAll('client.', `new BlindAPI({ baseUrl: service.base, token: 'a-test-token-c41f9e0b72', store, fetch: slow, ${own} }).`), [], env);
      assert.ok(code === 0 && written.includes('RESULT act') && written.includes('Reading the page') === drawn, `${own}, ${drawn}: ${written}`);
    }
  }
  // Its error output in a file or a pipe is no terminal: the variable draws nothing there, the argument does.
  const program = programFile(START + REQUEST);
  const env = { ...process.env, TERM: 'xterm', CI: undefined, BLINDAPI_PROGRESS: '1', NODE_TEST_CONTEXT: undefined };
  assert.equal((await run(process.execPath, [program], { env })).stderr, '');
  assert.ok((await run(process.execPath, [program], { env: { ...env, OPTIONS: '{"progress": true}' } })).stderr.includes('Reading the page'));
});

test('a display whose standard error is closed on it ends nothing', async () => {
  const program = spawn(process.execPath, [programFile(START + REQUEST)], { env: { ...process.env, NODE_TEST_CONTEXT: undefined, OPTIONS: '{"progress": true}' }, stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  program.stdout.on('data', (some) => (out += some));
  // Somebody reads the first frame and goes away.
  program.stderr.once('data', () => program.stderr.destroy());
  const code = await new Promise((resolve) => program.on('close', resolve));
  assert.deepEqual([code, out], [0, 'RESULT act\nAFTER\n']);
});

/** At Node's own prompt: a device whose first keys are there, and the rest on their way for as
 * long as anybody waits. */
const PROMPT = START.replace('new FakeService(params, undefined,', "new FakeService(params, fs.readFileSync(root + '/e2e/first-params.txt', 'utf8'),").replace(
  'if (/sessions|pages/',
  'if (/blobs.rest/.test(String(input))) await new Promise((resolve) => setTimeout(resolve, 60_000));\n  if (/sessions|pages/',
) + "Object.assign(globalThis, { begin: async () => (await client.device.setUp({ models: ['scribe'] }), 'KEYS' + ' THERE') });\n";

test("Node's prompt that is left while keys still go up says so in one line", async () => {
  const words = "This device's keys were still uploading when the program ended.";
  const leaving = (last: string, env: Record<string, string> = {}) => atATerminal(PROMPT, [['> ', 'await begin()\r'], ['KEYS THERE', last]], env, true);
  for (const last of ['.exit\r', '\x04']) {
    const { written, code, same } = await leaving(last);
    assert.ok(code === 0 && same, written);
    assert.equal(written.split(words).length, 2, written);
    assert.ok(screen(written).at(-1)!.endsWith('the next run carries on from there.'), written);
  }
  // Where the client shows nothing, it says nothing either.
  assert.ok(!(await leaving('.exit\r', { BLINDAPI_PROGRESS: '0' })).written.includes(words));
});

test('the sign-in shows its address and code at a terminal of any width', async () => {
  const program = `
const service2: typeof fetch = async (input) => String(input).endsWith('/device/start/')
  ? new Response(JSON.stringify({ device_code: 'a-made-up-secret', user_code: 'ABCD-EFGH', verification_uri: service.base + '/d/', verification_uri_complete: service.base + '/d/?code=ABCD-EFGH', expires_in: 600, interval: 1 }))
  : new Response(JSON.stringify({ code: 'sign_in_expired', detail: 'over' }), { status: 400 });
await new BlindAPI({ baseUrl: service.base, store, fetch: service2 }).signIn().catch((failure) => console.log('OVER ' + failure.name));
`;
  // With the display and without it: nothing has to be asked for to see them.
  for (const [columns, asked] of [[80, '1'], [40, '1'], [12, '1'], [80, undefined]] as const) {
    const { written, code } = await atATerminal(program, [], { BLINDAPI_PROGRESS: asked }, false, columns);
    assert.ok(code === 0 && written.includes('ABCD-EFGH') && written.includes('/d/?code=ABCD-EFGH'), `${columns}, ${asked}: ${written}`);
    assert.ok(!written.includes('a-made-up-secret'));
  }
});
