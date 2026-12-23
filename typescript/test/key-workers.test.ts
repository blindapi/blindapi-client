// The workers a page makes its keys with, over workers of the test's own that answer when
// they are told to: each part comes back as the part it is, whichever worker is done first;
// what a worker is handed leaves the page; and the workers end with the bundle.

import assert from 'node:assert/strict';
import { afterEach, test } from 'node:test';

import type { KeyWorkers } from '../dist/key-workers.js';

const { keyWorkers, room } = (await import('../dist/key-workers.js' as string)) as typeof import('../dist/key-workers.js');

interface Order {
  number: number;
  secret: Uint8Array;
  root: Uint8Array;
}

/** A worker of the test's: it keeps its orders and answers when the test has it answer. */
class Made {
  static all: Made[] = [];
  /** What each answers the module it is sent: `failed` for one that does not start. */
  static starts: object = { ready: true };
  onmessage?: (event: { data: unknown }) => void;
  onerror?: (event: { preventDefault(): void }) => void;
  orders: Order[] = [];
  ended = false;

  constructor() {
    Made.all.push(this);
  }

  postMessage(data: { module?: unknown } & Order, moved: ArrayBuffer[] = []): void {
    const given = structuredClone(data, { transfer: moved });
    if ('module' in given) queueMicrotask(() => this.answer(Made.starts));
    else this.orders.push(given);
  }

  answer(data: unknown): void {
    this.onmessage!({ data });
  }

  terminate(): void {
    this.ended = true;
  }
}

const own = Object.getOwnPropertyDescriptor(globalThis, 'Worker');
const started = async (most: number, starts: object = { ready: true }): Promise<KeyWorkers | undefined> => {
  Made.all = [];
  Made.starts = starts;
  Object.defineProperty(globalThis, 'Worker', { value: Made, configurable: true, writable: true });
  return keyWorkers({} as WebAssembly.Module, most);
};
afterEach(() => (own ? Object.defineProperty(globalThis, 'Worker', own) : Reflect.deleteProperty(globalThis, 'Worker')));

const ask = (workers: KeyWorkers, number: number, secret = new Uint8Array([1, 2, 3])) =>
  workers.make('params', undefined, secret, new Uint8Array(32).fill(7), 1000, 100, number);
const holding = (number: number) => Made.all.find((worker) => worker.orders.at(-1)?.number === number)!;

test('a part is the part it was asked for, whichever worker is done first', async () => {
  const workers = (await started(2))!;
  assert.equal(workers.width, 2);
  const secret = new Uint8Array([1, 2, 3]);
  const [one, two] = [ask(workers, 1, secret), ask(workers, 2)];
  // The secret left the page with the order: the page's copy is gone.
  assert.equal(secret.length, 0);
  assert.deepEqual([...holding(1).orders[0]!.secret], [1, 2, 3]);

  holding(2).answer({ number: 2, bytes: new Uint8Array([22]) });
  assert.deepEqual([...(await two)], [22]);
  // The one that is done takes the next order, while the first is still at its own.
  const three = ask(workers, 3);
  holding(3).answer({ number: 3, bytes: new Uint8Array([33]) });
  holding(1).answer({ number: 1, bytes: new Uint8Array([11]) });
  assert.deepEqual([[...(await one)], [...(await three)]], [[11], [33]]);
  assert.deepEqual(Made.all.map((worker) => worker.orders.length).sort(), [1, 2]);

  workers.end();
  assert.ok(Made.all.every((worker) => worker.ended));
});

test('a worker that fails, breaks, answers for another part or is ended gives no part', async () => {
  const workers = (await started(4))!;
  const asked = [1, 2, 3, 4].map((number) => ask(workers, number));
  const outcomes = Promise.allSettled(asked);
  holding(1).answer({ failed: true });
  holding(2).onerror!({ preventDefault() {} });
  holding(3).answer({ number: 1, bytes: new Uint8Array([11]) });
  workers.end();
  for (const outcome of await outcomes) {
    assert.equal(outcome.status, 'rejected');
    assert.equal((outcome as PromiseRejectedResult).reason.message, 'a part of the keys was not made by its worker');
  }
});

test('a page that can start none has none, and what was started is ended', async () => {
  assert.equal(await started(2, { failed: true }), undefined);
  assert.ok(Made.all.length === 2 && Made.all.every((worker) => worker.ended));
  Object.defineProperty(globalThis, 'Worker', { value: undefined, configurable: true });
  assert.equal(await keyWorkers({} as WebAssembly.Module, 2), undefined);
});

test('a device has at least one worker and at most four', () => {
  const rooms = [{}, { hardwareConcurrency: 4 }, { hardwareConcurrency: 8 }, { hardwareConcurrency: 16, deviceMemory: 4 }, { hardwareConcurrency: 1, deviceMemory: 0.5 }];
  assert.deepEqual(rooms.map(room), [1, 2, 4, 2, 1]);
});
