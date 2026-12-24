// What the tests share: the fixtures, a service in memory that answers as the reference does,
// programs run beside a test, and a made-up site with one sign-in form. The tests that run
// against the service itself need the service's own code and are not in the public repository.

import { execFile, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { Vault } from 'blindapi';
import type { Looked, MemoryStore, Model } from 'blindapi';

import type { FakeService } from './fake-service.ts';

import type * as Module from '../wasm/blindapi_wasm.js';

export const PACKAGE = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export const CLIENT = path.resolve(PACKAGE, '..');
export const E2E = path.join(CLIENT, 'e2e');

/** The name of the count of what was sent under a secret key: a file a key, named for the
 * key by a hash of it, as the library names it (`sdk/src/tally.rs`, `key_id`). */
export function countOfKey(secretName: string, key: Uint8Array): string {
  const id = createHash('sha256').update('blindapi count of a key\n').update(key).digest('hex').slice(0, 32);
  return secretName.replace(/^secret-/, 'count-').replace(/\.bin$/, `-${id}.json`);
}

/** Past the test runner's capture, so that what ran can be read in its output. */
export function say(line: string): void {
  fs.writeSync(2, `${line}\n`);
}

export interface FixturePage {
  id: string;
  snapshot: string;
  task: string;
  site: string;
  vault: [string, string][];
  /** What the probe said of each control, with the page as the one frame it is in. */
  facts: Record<string, Looked>;
  expect: { labels: string[]; actions: string[]; rows: unknown[]; positions: number[]; reply: { scores: number[]; square: number }[] };
}

/** The page half's fixtures: pages with what the reference makes of them. They were
 * recorded before the probe said whether a control is a plain one of the browser's own,
 * which all of theirs are. */
export function fixturePages(): Map<string, FixturePage> {
  const all = JSON.parse(fs.readFileSync(path.join(CLIENT, 'page/tests/fixtures/pages.json'), 'utf8'));
  const plain = (facts: Record<string, string>) => Object.fromEntries(Object.entries(facts).map(([id, fact]) => [id, fact.replace('"visible":', '"plain": true, "visible":')]));
  const url = (page: FixturePage) => /Page URL:\s*(\S+)/.exec(page.snapshot)![1]!;
  const looked = (page: FixturePage) => Object.fromEntries(Object.entries(plain(page.facts as never)).map(([id, answer]) => [id, { answer, frames: [url(page)] }]));
  return new Map((all.pages as FixturePage[]).map((page) => [page.id, { ...page, facts: looked(page) }]));
}

/** A fixture page's vault, with its saved login tied to the host the page came from. */
export function vaultOf(page: FixturePage): Vault {
  const url = /Page URL:\s*(\S+)/.exec(page.snapshot)![1]!;
  return new Vault(page.vault, { sites: { [page.site]: [new URL(url).hostname] } });
}

/** The reply rows the reference has for a fixture page: its scores and squares
 * at the slots the device reads (64 lanes of 512), zero elsewhere. */
export function referenceReply(page: FixturePage): Float64Array[] {
  const rows = Array.from({ length: 2 * page.expect.rows.length }, () => new Float64Array(32768));
  page.expect.positions.forEach((position, index) => {
    const place = position - 1;
    const [chunk, start] = [Math.floor(place / 64), (place % 64) * 512];
    rows[2 * chunk]!.set(page.expect.reply[index]!.scores, start);
    rows[2 * chunk + 1]![start] = page.expect.reply[index]!.square;
  });
  return rows;
}

/** Have a service in memory answer the pages it is sent as the reference answers these, one
 * after another, under the key `store` keeps when it is asked. (No real service has a
 * key: the module for tests has a sealer.) */
export async function answering(service: FakeService, store: Pick<MemoryStore, 'names' | 'get'>, pages: FixturePage[], params: string): Promise<void> {
  const wasm = await import('../wasm/blindapi_wasm.js');
  await wasm.default({ module_or_path: fs.readFileSync(path.join(PACKAGE, 'wasm/blindapi_wasm_bg.wasm')) });
  const left = [...pages];
  service.answerer = async () => {
    const page = left.shift();
    if (!page) throw new Error('a page was sent that the test has no answer for');
    const sealer = new wasm.Sealer(params, (await store.get(store.names().find((name) => name.startsWith('secret-actions-'))!))!);
    const reply = Buffer.concat(referenceReply(page).map((row) => sealer.seal(row)));
    sealer.free();
    return reply;
  };
}

export interface FixtureText {
  text: string;
  windows: unknown[];
  /** Places counted in characters, as the reference counts them. */
  spans: { start: number; end: number; label: string }[];
}

/** The text half's fixtures: made-up texts with the spans the reference finds. With
 * `set`, another model's: `heron-both-ways` is the entity model's. */
export function fixtureTexts(set = ''): FixtureText[] {
  return JSON.parse(fs.readFileSync(path.join(CLIENT, 'text/tests/fixtures', set, 'texts.json'), 'utf8')).texts;
}

/** What a test file made of folders and files: taken away when its process ends, whether its
 * tests passed or not (a test file runs in a process of its own). */
const made = new Set<string>();
process.on('exit', () => {
  for (const one of made) fs.rmSync(one, { recursive: true, force: true });
});
// (One stopped from outside, a test that ran out of time or a run cut short, ends the same way.)
for (const [signal, code] of [['SIGTERM', 143], ['SIGINT', 130]] as const) process.once(signal, () => process.exit(code));

/** A folder of a test's own, gone when the test file's process ends. */
export function scratch(name: string): string {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), `blindapi-ts-${name}-`));
  made.add(folder);
  return folder;
}

/** A program's source where the package's own name resolves. */
export function programFile(source: string): string {
  const folder = path.join(PACKAGE, 'test/.tmp');
  fs.mkdirSync(folder, { recursive: true });
  const file = path.join(folder, `${Date.now()}-${Math.random().toString(16).slice(2)}-program.ts`);
  fs.writeFileSync(file, source);
  made.add(file);
  return file;
}

/** A program of its own, given as its source: what it printed. */
export function runProgram(source: string, env: Record<string, string | undefined>, given = ''): string {
  const done = spawnSync(process.execPath, [programFile(source)], { env: { ...process.env, ...env }, input: given, encoding: 'utf8' });
  if (done.status !== 0) throw new Error(`the program failed:\n${done.stderr}`);
  return done.stdout;
}

/** `runProgram` without waiting where it stands, for programs that run at the same time. */
export function startProgram(source: string, env: Record<string, string | undefined>): Promise<string> {
  return new Promise((resolve, reject) => {
    execFile(process.execPath, [programFile(source)], { env: { ...process.env, ...env } }, (failure, out, err) =>
      failure ? reject(new Error(`the program failed:\n${err}`)) : resolve(out),
    );
  });
}

/** A model's own device in the module, for asking it for what no namespace of the package
 * offers: the refusals are the library's, not only the absence of a method. */
export function lowLevel<T>(model: Model, work: (device: Module.Device) => Promise<T>): Promise<T> {
  return (model as unknown as { device(work: (device: Module.Device) => Promise<T>): Promise<T> }).device(work);
}

export interface Site {
  url: string;
  submitted: Record<string, string>[];
  close(): Promise<void>;
}

/** A made-up site with one sign-in form, on 127.0.0.1, that records what was submitted. `more` is
 * put at the end of the form's page. */
export async function startSite(more = ''): Promise<Site> {
  const page = (name: string) => fs.readFileSync(path.join(E2E, 'site', name), 'utf8').replace('</body>', name === 'signin.html' ? `${more}</body>` : '</body>');
  const submitted: Record<string, string>[] = [];
  const server = http.createServer((request, response) => {
    if (request.method === 'POST') {
      const chunks: Buffer[] = [];
      request.on('data', (chunk) => chunks.push(chunk));
      request.on('end', () => {
        submitted.push(Object.fromEntries(new URLSearchParams(Buffer.concat(chunks).toString())));
        response.writeHead(303, { Location: '/done' }).end();
      });
      return;
    }
    response.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    response.end(page(request.url === '/done' ? 'done.html' : 'signin.html'));
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address() as { port: number };
  const close = () => new Promise<void>((resolve) => server.close(() => resolve()));
  return { url: `http://127.0.0.1:${port}`, submitted, close };
}
