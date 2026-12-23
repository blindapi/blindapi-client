// The workers that make a device's keys beside the page (`key-worker.ts`), as the library's
// core uses them: it says which part it wants next and sends each as it comes
// (`wasm/src/workers.rs`). Dedicated workers of this page, started for one bundle and ended
// with it on every way out; never a shared worker or a service worker, never shared memory.

import type { PartAnswer, PartOrder } from './key-worker.js';

/** What the module's core is given to have the parts of one bundle made with. */
export interface KeyWorkers {
  /** How many parts are made at a time. */
  readonly width: number;
  /** The bytes of one part. `secret` and `root` are copies made for this call: they are moved
   * to a worker, out of this page. */
  make(params: string, first: string | undefined, secret: Uint8Array, root: Uint8Array, size: number, partSize: number, number: number): Promise<Uint8Array>;
  /** The bundle is made, or is not going to be. */
  end(): void;
}

/** How many workers a device has room for. Each holds a module of its own and keeps a core
 * busy, and the page is to go on being usable. */
export function room(device: { hardwareConcurrency?: number; deviceMemory?: number } = navigator): number {
  const cores = device.hardwareConcurrency || 2;
  // Gigabytes, where the browser says (Chromium); elsewhere a computer is told from a phone
  // by its cores.
  const memory = device.deviceMemory ?? (cores >= 8 ? 8 : 4);
  return Math.max(1, Math.min(4, cores - 1, Math.floor(memory / 2)));
}

/** What a worker answers next, or that it broke. Nothing of an error's event is kept: it may
 * name what the worker was doing. */
function answer<T>(worker: Worker): Promise<T | { failed: true }> {
  return new Promise((resolve) => {
    worker.onmessage = ({ data }: MessageEvent<T>) => resolve(data);
    worker.onmessageerror = () => resolve({ failed: true });
    worker.onerror = (event) => {
      event.preventDefault();
      resolve({ failed: true });
    };
  });
}

/** Workers for one bundle, or `undefined` where the page cannot have any (no `Worker`, a
 * policy that forbids it, a script a bundler left behind): the keys are then made in the
 * page, as they are without. Once workers have started, one that fails fails the bundle. */
export async function keyWorkers(module: WebAssembly.Module, most = room()): Promise<KeyWorkers | undefined> {
  if (typeof Worker === 'undefined') return undefined;
  const all: Worker[] = [];
  let over!: () => void;
  const atEnd = new Promise<{ failed: true }>((resolve) => (over = () => resolve({ failed: true })));
  const end = () => {
    for (const worker of all) worker.terminate();
    over();
  };

  try {
    const started: Promise<{ ready: true } | { failed: true }>[] = [];
    for (let made = 0; made < most; made++) {
      // Written so, in one expression, because that is what a bundler looks for.
      const worker = new Worker(new URL('./key-worker.js', import.meta.url), { type: 'module' });
      all.push(worker);
      started.push(answer(worker));
      worker.postMessage({ module });
    }
    if ((await Promise.all(started)).some((one) => 'failed' in one)) throw new Error('a worker did not start');
  } catch {
    end();
    return undefined;
  }

  // The core asks for no more parts at a time than there are workers, so one is always free.
  const idle = [...all];
  const make: KeyWorkers['make'] = async (params, first, secret, root, size, partSize, number) => {
    const worker = idle.pop();
    if (!worker) {
      secret.fill(0);
      root.fill(0);
      throw new Error('more parts of the keys were asked for than there are workers');
    }
    // A worker has one order at a time, so what it answers next is the answer to this one.
    const made = answer<PartAnswer>(worker);
    const order: PartOrder = { params, first, secret, root, size, partSize, number };
    worker.postMessage(order, [secret.buffer, root.buffer]);
    // A part that is on its way when the workers are ended is never answered.
    const given = await Promise.race([made, atEnd]);
    if ('failed' in given || given.number !== number) throw new Error('a part of the keys was not made by its worker');
    idle.push(worker);
    return given.bytes;
  };
  return { width: all.length, make, end };
}
