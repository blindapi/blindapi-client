// A service in memory, as a `fetch`, for the key upload alone: a release that takes a
// device's keys in two uploads, bundles and their rests in parts, and their failures. It answers as the Rust library's own
// stand-in does (`sdk/tests/support/fake.rs`); no session and no page.
//
// It also has one session, always ready, and pages: a page's reply is whatever the test's
// `answerer` makes of what was sent, which is how a test hands back a reply that opens or
// one that does not.
//
// It keeps no classes of model apart: an account has one bundle here whatever class a device
// names, which is a server that does not do its part. The tests of the classes
// lean on that: what holds, holds on the device.

import { createHash } from 'node:crypto';

const BASE = 'http://127.0.0.1:9';
const PART = 1 << 20;
const sha256 = (bytes: Uint8Array | string) => createHash('sha256').update(bytes).digest('hex');

interface Parts {
  id: string;
  chain: string;
  size: number;
  stated: Map<number, string>;
  parts: Map<number, Uint8Array>;
  ready: boolean;
  refused?: string;
  /** It arrived, and the service has yet to find that it cannot be used. */
  doomed?: boolean;
  rest?: Parts;
}

const count = (held: Parts) => Math.ceil(held.size / PART);
const arrived = (held: Parts) => [...held.parts.keys()].filter((n) => sha256(held.parts.get(n)!) === held.stated.get(n)).sort((a, b) => a - b);
function digest(held: Parts): string | null {
  const all = createHash('sha256');
  for (let n = 1; n <= count(held); n++) {
    const stated = held.stated.get(n);
    if (!stated) return null;
    all.update(Buffer.from(stated, 'hex'));
  }
  return all.digest('hex');
}

export class FakeService {
  readonly base = BASE;
  /** Every request, as its method and its path with ids taken out. */
  readonly log: string[] = [];
  /** What each bundle was registered with. */
  readonly registered: { size: number; chain: string; model: string; class: string }[] = [];
  /** The numbers of the rest's parts that arrived, counting repeats. */
  readonly restPartsReceived: number[] = [];
  /** The next attempt to send this part of a rest gets no answer at all. */
  loseRestPart?: number;
  /** This many rests, once whole, turn out to be unusable. */
  refuseRests = 0;
  /** No new bundle is taken: whatever a device would renew its key with is refused. */
  refuseBundles = false;
  /** The release names its first file by this hash instead of the file's own. */
  firstNamed?: string;
  /** Models in service beside `scribe`, on the same chain and with the same file. */
  also: string[] = [];
  /** A server that lies: every release says its model's keys are of this class. */
  classStated?: string;
  /** A server that lies: this model's release, whichever model a device asks for. */
  releaseOf?: string;
  /** A page's ciphertexts in, its reply's out. */
  answerer: (sent: Uint8Array) => Uint8Array | Promise<Uint8Array> = () => new Uint8Array(0);
  /** The client model files of models beside `scribe` that have one of their own. */
  files: Record<string, Uint8Array> = {};
  /** The service gave the account's keys up, and says why (`keys`) when it is asked for them. */
  gone?: string;
  /** However often keys are sent, the next session finds none. */
  alwaysGone = false;
  /** This many requests from now on find their session over. */
  sessionsOver = 0;
  /** A session's answer does not say which bundle it is with, as before the service did. */
  sessionsNameNoBundle = false;
  /** Pages registered, counting every one. */
  pages = 0;
  /** A server that writes what it likes into its answers: every JSON answer of the
   * service's own calls is handed to this before it goes. */
  rewrite?: (body: Record<string, unknown>) => void;
  readonly #sent = new Map<string, Uint8Array>();
  readonly #sizes = new Map<string, [number, number]>();

  /** A page as the service records it. */
  #page(id: string, state: string): Record<string, unknown> {
    const [ciphertexts, size] = this.#sizes.get(id)!;
    return {
      id,
      state,
      ciphertexts,
      size,
      reply_ciphertexts: 2 * ciphertexts,
      reply_size: null,
      compute_seconds: null,
      failure: '',
      failure_detail: '',
      created_at: '2026-01-01T00:00:00Z',
      finished_at: null,
    };
  }
  current?: Parts;
  #uploading?: Parts;
  #made = 0;
  readonly #params: string;
  readonly #first?: string;
  readonly #model: Uint8Array;

  constructor(params: string, first: string | undefined, model: Uint8Array) {
    this.#params = params;
    this.#first = first;
    this.#model = model;
  }

  /** The keys in a bundle or a rest, by name: its first line. */
  static names(file: Uint8Array): string[] {
    const line = Buffer.from(file.subarray(0, file.indexOf(10))).toString();
    return (JSON.parse(line) as { name: string }[]).map((key) => key.name);
  }

  static whole(held: Parts): Uint8Array {
    return Buffer.concat([...held.parts.keys()].sort((a, b) => a - b).map((n) => held.parts.get(n)!));
  }

  /** Another device's keys take the place of the account's bundle. */
  replaceBundle(): void {
    this.current = { id: `bundle${++this.#made}`, chain: sha256(this.#params), size: 1, stated: new Map(), parts: new Map(), ready: true };
  }

  /** The account's keys are deleted, or were kept their time. */
  dropKeys(why: string): void {
    this.current = undefined;
    this.gone = why;
  }

  /** The service gives up a rest that was not finished. */
  giveUpRest(): void {
    if (this.current) this.current.rest = undefined;
  }

  since(mark: number): string[] {
    return this.log.slice(mark);
  }

  #json(held: Parts): unknown {
    const rest = held.rest;
    if (rest?.doomed) {
      // The service finds a rest it cannot use.
      Object.assign(rest, { doomed: false, ready: false, refused: 'a_made_up_reason', parts: new Map(), stated: new Map() });
    }
    const state = (of: Parts) => (of.refused ? 'refused' : of.ready ? 'ready' : 'uploading');
    const listed = (of: Parts) => arrived(of).map((number) => ({ number, sha256: of.stated.get(number) }));
    return {
      id: held.id,
      state: state(held),
      chain: held.chain,
      size: held.size,
      part_size: PART,
      parts: count(held),
      digest: digest(held),
      arrived: held.ready ? [] : listed(held),
      replaces: null,
      created_at: '2026-01-01T00:00:00Z',
      completed_at: held.ready ? '2026-01-01T00:00:01Z' : null,
      serves: held.ready ? [held.chain, ...(rest?.ready ? [rest.chain] : [])] : [],
      rest: rest && {
        state: state(rest),
        chain: rest.chain,
        size: rest.size,
        parts: count(rest),
        digest: rest.ready ? digest(rest) : null,
        refused: rest.refused ?? null,
        completed_at: null,
        arrived: state(rest) === 'uploading' ? listed(rest) : [],
      },
    };
  }

  readonly fetch: typeof globalThis.fetch = async (input, init) => {
    const url = new URL(String(input));
    const method = init?.method ?? 'GET';
    const pieces = url.pathname.split('/').filter(Boolean);
    const known = ['api', 'blindapi', 'release', 'bundles', 'current', 'parts', 'complete', 'rest', 'blobs', 'params', 'first-params', 'model', 'part', 'sessions', 'pages', 'submit', 'page', 'in', 'out'];
    const shape = pieces.map((piece) => (known.includes(piece) ? piece : '*')).join('/');
    this.log.push(`${method} /${shape}${url.pathname.endsWith('/') ? '/' : ''}`);
    const answer = (status: number, body: unknown) => {
      if (body && typeof body === 'object') this.rewrite?.(body as Record<string, unknown>);
      return new Response(JSON.stringify(body), { status });
    };
    const refusal = (status: number, code: string) => answer(status, { code, detail: code });
    const link = (how: string, key: string) => ({ method: how, url: `${BASE}/blobs/${key}`, headers: {}, expires_at: '2030-01-01T00:00:00Z' });
    const body = init?.body as Uint8Array | string | undefined;
    const given = () => JSON.parse(typeof body === 'string' ? body : Buffer.from(body!).toString());

    if (pieces[0] === 'blobs') {
      const [, what, id, number] = pieces;
      if (what === 'page') {
        if (number === 'in') {
          this.#sent.set(id!, new Uint8Array(body as Uint8Array));
          return new Response(null, { status: 200 });
        }
        return new Response((await this.answerer(this.#sent.get(id!)!)) as BodyInit);
      }
      if (method === 'GET') {
        const file = { params: Buffer.from(this.#params), 'first-params': Buffer.from(this.#first ?? ''), model: (id && this.files[id]) || this.#model }[what!];
        return new Response(file as BodyInit);
      }
      const held = what === 'rest' ? this.current?.rest : this.#uploading;
      const bytes = new Uint8Array(body as Uint8Array);
      if (what === 'rest' && this.loseRestPart === Number(number)) {
        this.loseRestPart = undefined;
        throw new TypeError('the connection was lost');
      }
      const owner = what === 'rest' ? this.current?.id : this.#uploading?.id;
      if (!held || owner !== id || held.ready || held.refused) return refusal(400, 'upload_closed');
      if (held.stated.get(Number(number)) !== sha256(bytes)) return refusal(400, 'checksum_mismatch');
      held.parts.set(Number(number), bytes);
      if (what === 'rest') this.restPartsReceived.push(Number(number));
      return new Response(null, { status: 200 });
    }

    const call = pieces.slice(2);
    const [whole, first] = [sha256(this.#params), this.#first === undefined ? undefined : sha256(this.#first)];
    if (call[0] === 'release') {
      const file = (key: string, bytes: Uint8Array | string) => ({ sha256: sha256(bytes), size: Buffer.byteLength(bytes), download: link('GET', key) });
      const asked = url.searchParams.get('model') ?? 'scribe';
      if (!['scribe', ...this.also].includes(asked)) return refusal(404, 'no_release');
      const model = this.releaseOf ?? asked;
      return answer(200, {
        name: `${model}-1`,
        model,
        class: this.classStated ?? { scribe: 'actions', tacet: 'spans', heron: 'spans', cascade: 'spans' }[model],
        chain: whole,
        params: file('params', this.#params),
        client_model: file(`model/${model}`, this.files[model] ?? this.#model),
        ciphertext_bytes: null,
        limits: { bundle_bytes: 2 ** 32, page_ciphertexts: 16, page_bytes: 2 ** 28, wait_seconds: 25 },
        first: this.#first === undefined ? null : { chain: this.firstNamed ?? first, params: file('first-params', this.#first) },
      });
    }
    const [, id, third, fourth] = call;
    if (call[0] === 'sessions') {
      if (method === 'POST' && id === undefined) {
        if (this.alwaysGone) this.dropKeys('expired');
        if (!this.current?.ready) return refusal(400, 'no_bundle');
      }
      if (method === 'POST' && third === 'pages' && this.sessionsOver > 0) {
        this.sessionsOver -= 1;
        return refusal(400, 'session_not_ready');
      }
      // (A session says which bundle it is with: a device takes none for its own that names another's, or none.)
      const session = { id: 'session1', state: 'ready', revision: 1, created_at: '2026-01-01T00:00:00Z', chain: whole, bundle: this.sessionsNameNoBundle ? null : (this.current?.id ?? null) };
      if (third !== 'pages') return answer(200, session);
      this.pages += 1;
      const page = `page${this.pages}`;
      const asked = given();
      this.#sizes.set(page, [asked.ciphertexts, asked.size]);
      return answer(201, { ...this.#page(page, 'uploading'), upload: link('PUT', `page/${page}/in`) });
    }
    if (call[0] === 'pages') {
      if (third === 'submit') return answer(200, { message: 'The page is queued.' });
      return answer(200, { ...this.#page(id!, 'done'), download: link('GET', `page/${id}/out`) });
    }
    if (method === 'POST' && call.length === 1) {
      if (this.refuseBundles) return refusal(503, 'unavailable');
      const asked = given();
      this.registered.push(asked);
      if (![whole, first].includes(asked.chain)) return refusal(400, 'no_such_chain');
      this.#uploading = { id: `bundle${++this.#made}`, chain: asked.chain, size: asked.size, stated: new Map(), parts: new Map(), ready: false };
      return answer(201, this.#json(this.#uploading));
    }
    if (method === 'GET' && id === 'current') return this.current ? answer(200, this.#json(this.current)) : answer(404, { code: 'no_bundle', detail: 'no_bundle', ...(this.gone && { keys: this.gone }) });
    const held = [this.#uploading, this.current].find((bundle) => bundle?.id === id);
    // (A device asks after its own bundle by its id; why one is gone, where this service says.)
    if (method === 'GET' && call.length === 2) return held ? answer(200, this.#json(held)) : answer(404, { code: 'not_found', detail: 'Not found.', ...(this.gone && { keys: this.gone }) });
    if (method === 'DELETE' && call.length === 2) {
      if (!held) return refusal(404, 'not_found');
      if (held === this.current) this.current = undefined;
      return answer(200, {});
    }
    const links = (of: Parts, what: string) => {
      const asked = given().parts as { number: number; sha256: string }[];
      for (const part of asked) of.stated.set(part.number, part.sha256);
      return answer(200, { part_links: asked.map((part) => ({ number: part.number, size: 0, upload: link('PUT', `${what}/${id}/${part.number}`) })) });
    };
    const missing = (of: Parts) => arrived(of).length !== count(of);
    if (third === 'parts') return !held ? refusal(404, 'not_found') : held.ready ? refusal(400, 'bundle_not_uploading') : links(held, 'part');
    if (third === 'complete') {
      if (!held) return refusal(404, 'not_found');
      if (held.ready) return refusal(400, 'bundle_not_uploading');
      if (missing(held)) return refusal(400, 'parts_missing');
      held.ready = true;
      this.current = held;
      this.#uploading = undefined;
      return answer(200, this.#json(held));
    }
    // The rest: every call for a bundle that is not the account's ready one is not found.
    if (third !== 'rest') throw new Error(`no such call: ${method} ${url.pathname}`);
    const bundle = this.current?.id === id ? this.current : undefined;
    if (!bundle) return refusal(404, 'not_found');
    const rest = bundle.rest && !bundle.rest.ready && !bundle.rest.refused ? bundle.rest : undefined;
    if (fourth === undefined) {
      const asked = given();
      if (bundle.rest?.ready) return refusal(400, 'bundle_complete');
      if (asked.completes !== digest(bundle)) return refusal(400, 'not_this_bundle');
      if (asked.chain !== whole || bundle.chain !== first) return refusal(400, 'no_such_chain');
      bundle.rest = { id: '', chain: whole, size: asked.size, stated: new Map(), parts: new Map(), ready: false };
      return answer(201, this.#json(bundle));
    }
    if (!rest) return refusal(400, 'rest_not_uploading');
    if (fourth === 'parts') return links(rest, 'rest');
    if (missing(rest)) return refusal(400, 'parts_missing');
    rest.ready = true;
    if (this.refuseRests > 0) {
      this.refuseRests -= 1;
      rest.doomed = true;
    }
    return answer(200, { ...(this.#json({ ...bundle, rest: { ...rest, doomed: false } }) as object) });
  };
}
