// The device's line of uploads and renewals and Node's look at a program's end, taken from the
// source and run by themselves with promises this test holds, a clock it ticks and one open
// connection as if an upload held it. What is held: a wait of the program's, through
// everything in line before it, keeps the program from its end; a stop reaches only the
// upload that is in the lanes, and never a renewal somebody waits for; two uploads nobody
// waits for are each stopped. And what a page installs of a token it was given.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
import { Socket } from 'node:net';
import path from 'node:path';
import { test } from 'node:test';

import { PACKAGE } from './support.ts';

const source = (name: string) => fs.readFileSync(path.join(PACKAGE, 'src', `${name}.ts`), 'utf8');
/** A module's code without its imports and exports, as a function's body. */
const body = (code: string) => stripTypeScriptTypes(code.replace(/^import .*$/gm, '').replace(/^export /gm, ''));

/** A promise and what settles it. */
function held(): { promise: Promise<void>; resolve: () => void } {
  let resolve = () => undefined as void;
  const promise = new Promise<void>((settle) => (resolve = settle));
  return { promise, resolve };
}

type Beside = (upload: Promise<unknown>, awaited: () => boolean, stop: () => void) => void;
interface Device {
  setUp(options: { models: string[]; rest?: string }): Promise<void>;
  sendRest(): Promise<unknown>;
  renew(options: { model: string }): Promise<boolean>;
  readonly rest: Promise<unknown> | undefined;
}
const Device = Function(`${body(source('device'))}\nreturn Device`)() as new (devices: unknown, onSetUp: undefined, beside: Beside) => Device;

/** Node's look at the program's end, over a process, a clock and a connection of the test's. */
const node = source('node');
const looking = node.slice(node.indexOf('/** The sessions to end'), node.indexOf('/** The uploads that are not'));
const monitor = Function('process', 'setInterval', 'Socket', `${body(looking)}\nreturn { endBefore, endWithProgram }`) as (
  process: unknown,
  setInterval: unknown,
  socket: unknown,
) => { endBefore(beside: object, stays: boolean, ends: boolean): void; endWithProgram(sessions: object, opened: object): void };

/** A program with one session and a device whose first upload goes on until `release`. */
function program() {
  let tick: () => Promise<void> = async () => undefined;
  const counts = { ended: 0, stops: 0 };
  const watch = monitor({ stdout: {}, stderr: {}, once() {}, getActiveResourcesInfo: () => ['TCPSocketWrap'] }, (look: () => Promise<void>) => ((tick = look), { unref() {} }), Socket);
  watch.endWithProgram({ endWithProgram: async () => (counts.ended++, true) }, { id: 'a-made-up-session' });
  const release = held();
  let first = true;
  const native = {
    setUp: async () => undefined,
    keyClass: 'actions',
    sendRest: async () => {
      if (first) (first = false), await release.promise;
      return ['arrived'];
    },
  };
  const devices = { account: async () => 'made-up', run: async (_model: string, work: (device: unknown) => unknown) => work(native), during: (work: () => unknown) => work(), stop: () => counts.stops++ };
  const device = new Device(devices, undefined, (upload, awaited, stop) => watch.endBefore({ upload, awaited, stop, say() {}, cutShort() {} }, false, true));
  const looks = async () => {
    for (let at = 0; at < 6; at++) await tick();
  };
  return { device, counts, looks, release };
}

test('a wait of the program, through what is in line before it, keeps it from its end', async () => {
  // Each gives what the program waits for once that wait is there.
  const waits: Record<string, (device: Device) => Promise<{ waiting: unknown }>> = {
    'the rest, read': async (device) => ({ waiting: device.rest }),
    'the rest of an upload in line, read': async (device) => (await device.setUp({ models: ['scribe'] }), { waiting: device.rest }),
    'sendRest in line': async (device) => ({ waiting: device.sendRest() }),
    'a set-up that waits, in line': async (device) => ({ waiting: device.setUp({ models: ['scribe'], rest: 'wait' }) }),
  };
  for (const [what, wait] of Object.entries(waits)) {
    const { device, counts, looks, release } = program();
    await device.setUp({ models: ['scribe'] });
    const { waiting } = await wait(device);
    await looks();
    assert.deepEqual(counts, { ended: 0, stops: 0 }, what);
    release.resolve();
    await waiting;
    await device.rest;
  }
});

test('an upload nobody waits for is stopped at the end, each of two in line in its turn', async () => {
  for (const uploads of [1, 2]) {
    const { device, counts, looks, release } = program();
    for (let one = 0; one < uploads; one++) await device.setUp({ models: ['scribe'] });
    await looks();
    // The one in the lanes is stopped, and the session ended first.
    assert.deepEqual(counts, { ended: 1, stops: 1 }, `${uploads}`);
    release.resolve();
    await device.rest;
  }
});

test('a renewal somebody waits for is never what a stop reaches', async () => {
  let tick: () => Promise<void> = async () => undefined;
  const watch = monitor({ stdout: {}, stderr: {}, once() {}, getActiveResourcesInfo: () => ['TCPSocketWrap'] }, (look: () => Promise<void>) => ((tick = look), { unref() {} }), Socket);
  const Devices = Function('UnusableError', `${body(source('native'))}\nreturn Devices`)(Error);
  const begun = held();
  const release = held();
  const stopped: (string | undefined)[] = [];
  const module = {
    isApiKey: () => false,
    isWholeApiKey: () => false,
    Device: class {
      doing?: string;
      sign() {}
      async setUp() {}
      async renew() {
        this.doing = 'the renewal';
        begun.resolve();
        await release.promise;
        this.doing = undefined;
        return false;
      }
      async sendRest() {
        return ['arrived'];
      }
      stop() {
        stopped.push(this.doing);
      }
    },
  };
  const devices = new Devices('http://127.0.0.1:9', {}, async () => module, undefined, 'made-up', false, { attach() {} });
  const device = new Device(devices, undefined, (upload, awaited, stop) => watch.endBefore({ upload, awaited, stop, say() {}, cutShort() {} }, false, true));
  const renewing = device.renew({ model: 'scribe' });
  await begun.promise;
  await device.setUp({ models: ['scribe'] });
  for (let at = 0; at < 6; at++) await tick();
  assert.deepEqual(stopped, []);
  release.resolve();
  await renewing;
  await device.rest;
});

test('a page installs no empty, blank or partial token, and a device token as it is', async () => {
  const Devices = Function('UnusableError', `${body(source('native'))}\nreturn Devices`)(Error);
  const module = async () => ({ isApiKey: (token: string) => token.startsWith('blindapi_key_'), isWholeApiKey: (token: string) => /^blindapi_key_[A-Za-z0-9]{49}$/.test(token) });
  for (const [token, installed] of [['', false], [' ', false], ['blindapi_key_x', false], ['a-made-up-device-token', true]] as const) {
    const devices = new Devices('http://127.0.0.1:9', {}, module, undefined, token, false, { attach() {} }, undefined, undefined, 'no API key in a page');
    assert.equal(await devices.account().then((signed: string | undefined) => signed !== undefined, () => false), installed, JSON.stringify(token));
  }
});
