// A connection the service closed, in Node: a request that only asks is sent once more, on a
// new connection, when no answer had begun (`Request::again` in the Rust library, which says
// which requests those are; `sdk/tests/connections.rs` goes through them all), and nothing
// else is.

import assert from 'node:assert/strict';
import net from 'node:net';
import { test } from 'node:test';
import type { TestContext } from 'node:test';

import { BlindAPI, MemoryStore, UnreachableError } from 'blindapi';

import { runProgram, scratch } from './support.ts';

const USAGE = '{"totals": {"pages": 0, "ciphertexts": 0, "compute_seconds": 0}, "pages": []}';
const answer = (body: string) => `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.length}\r\n\r\n${body}`;

/** A service that does `way` with every request, the first being 0, and a client of it.
 * `asked` is the connection every request came on. */
async function serving(t: TestContext, way: (connection: net.Socket, request: number) => void) {
  const asked: number[] = [];
  let [connections, requests] = [0, 0];
  const open = new Set<net.Socket>();
  const server = net.createServer((connection) => {
    const mine = connections++;
    open.add(connection);
    connection.on('error', () => undefined);
    connection.on('data', () => {
      asked.push(mine);
      way(connection, requests++);
    });
  });
  t.after(() => {
    server.close();
    for (const connection of open) connection.destroy();
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const lines: string[] = [];
  const say = (line: string) => void lines.push(line);
  const client = new BlindAPI({
    baseUrl: `http://127.0.0.1:${(server.address() as net.AddressInfo).port}`,
    token: 'a-test-token-c41f9e0b72',
    store: new MemoryStore(),
    logger: { debug: say, info: say, warn: say, error: say },
    logLevel: 'debug',
  });
  return { client, asked, lines };
}

const ways: Record<string, (connection: net.Socket) => void> = {
  'closes it': (connection) => void connection.end(),
  'resets it': (connection) => void connection.resetAndDestroy(),
  'cuts the head short': (connection) => void connection.end('HTTP/1.1 200 OK\r\n'),
};

for (const [name, way] of Object.entries(ways)) {
  test(`a service that ${name}: what asks goes twice and no more, anything else once`, async (t) => {
    const { client, asked, lines } = await serving(t, way);
    await assert.rejects(client.usage(), UnreachableError);
    assert.deepEqual(asked, [0, 1]);
    assert.equal(lines.filter((line) => line.includes('sent once more')).length, 1);
    asked.length = 0;
    await assert.rejects(client.beginSignIn({ name: 'a test' }), UnreachableError);
    assert.equal(asked.length, 1);
  });
}

test('a connection closed under a request is not noticed, and a body cut short is not asked for again', async (t) => {
  const once = await serving(t, (connection, request) => void (request === 1 ? connection.resetAndDestroy() : connection.write(answer(USAGE))));
  for (let call = 0; call < 2; call++) assert.equal((await once.client.usage()).totals.pages, 0);
  assert.equal(once.asked.length, 3);
  assert.notEqual(once.asked[2], once.asked[1]);
  const cut = await serving(t, (connection) => void connection.end(answer(USAGE).slice(0, -20)));
  await assert.rejects(cut.client.usage(), UnreachableError);
  assert.deepEqual(cut.asked, [0]);
});

test('a program that ends with the service out of reach says so in one line, where it logs', () => {
  const source = `import { BlindAPI } from 'blindapi';
const client = new BlindAPI({ baseUrl: 'http://127.0.0.1:9', token: 'a-test-token-c41f9e0b72', logger: { ...console, warn: console.log } });
client.sessions.opened = { id: 'made-up' };
`;
  const said = runProgram(source, { BLINDAPI_HOME: scratch('nothing-listens') }).trimEnd().split('\n');
  assert.equal(said.length, 1, said.join('\n'));
  assert.match(said[0]!, /^blindapi\.session: the session was not ended with the program \(.*\): one left alone ends after a few idle minutes$/);
});
