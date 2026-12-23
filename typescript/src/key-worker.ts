// A web worker that makes parts of a device's keys, so that the page they are made for goes
// on answering: a script of its own, started by `key-workers.ts` and by nothing else. It
// loads the same module as the page and calls one function of it, the library's own
// (`makePart`), so nothing of how a key is made is written here.
//
// What an order holds is as secret as anything there is: the secret key and the root the
// keys' seeds grow from, moved here as copies made for this worker alone. They are wiped
// when the part was made or was not, never sent on, and in no answer: a failure says only
// that there was one. A worker that is ended in the middle of an order wipes nothing: its
// memory goes back to the browser as it is, since waiting for the part would hold up a
// set-up that was given up.

import init, { makePart } from '../wasm/blindapi_wasm.js';

/** What the page asks for: one part of a bundle. */
export interface PartOrder {
  /** The release's file, and for the rest of a bundle the file whose keys are there already. */
  params: string;
  first: string | undefined;
  secret: Uint8Array;
  root: Uint8Array;
  size: number;
  partSize: number;
  number: number;
}

/** What comes back: the part under its own number, or that it could not be made. */
export type PartAnswer = { number: number; bytes: Uint8Array } | { failed: true };

/** What a worker's own scope is, as far as this script uses it. */
interface Scope {
  onmessage: ((event: { data: { module: WebAssembly.Module } | PartOrder }) => void) | null;
  postMessage(answer: PartAnswer | { ready: true }, moved: ArrayBufferLike[]): void;
}
const scope = globalThis as unknown as Scope;

scope.onmessage = async ({ data }) => {
  if ('module' in data) {
    try {
      await init({ module_or_path: data.module });
      scope.postMessage({ ready: true }, []);
    } catch {
      scope.postMessage({ failed: true }, []);
    }
    return;
  }
  const { params, first, secret, root, size, partSize, number } = data;
  let answer: PartAnswer = { failed: true };
  try {
    answer = { number, bytes: makePart(params, first, secret, root, size, partSize, number) };
  } catch {
    // Said by the answer, and nothing of the order with it.
  } finally {
    secret.fill(0);
    root.fill(0);
  }
  scope.postMessage(answer, 'bytes' in answer ? [answer.bytes.buffer] : []);
};
