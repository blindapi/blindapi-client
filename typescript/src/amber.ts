// Amber: a text's embedding, a vector for searching and comparing texts by meaning.
//
// `client.amber.embed(text)` resolves to the vector. The text is read and encrypted on this
// device, the service computes on it without seeing it, and the reply is opened here.
//
// A vector says about as much as its text does: whoever is given the vectors is given, near
// enough, the texts. Keep them where you would keep the texts. In particular, do not send
// them back to the service you kept the texts from.

import { Model } from './sessions.js';
import type { Session, Surroundings } from './sessions.js';

/**
 * A text's vector, as it left the library: 384 whole numbers from -127 to 127 and the step
 * they are counted in. Logged or serialised it shows no number of itself; read `values` or
 * `vector` for them.
 */
export class Embedding {
  readonly step: number;
  /** Whether the text was longer than the model reads: this is then the vector of its beginning. */
  readonly cutShort: boolean;
  /** Which encoder made it: 12 hex digits, the same for every vector of one encoder. Keep it
   * with the vector. Vectors that differ here can't be compared. */
  readonly encoder: string;
  readonly #values: Int8Array;

  /** @internal */
  constructor(values: number[], step: number, cutShort: boolean, encoder: string) {
    this.#values = Int8Array.from(values);
    this.step = step;
    this.cutShort = cutShort;
    this.encoder = encoder;
  }

  /** The vector's numbers in steps of `step`: small to store, and enough to compare by. A copy. */
  get values(): Int8Array {
    return this.#values.slice();
  }

  /** The vector as numbers: `values` times `step`. */
  get vector(): number[] {
    return Array.from(this.#values, (value) => value * this.step);
  }
}

function embeddingOf(released: string | undefined): Embedding | undefined {
  if (released === undefined) return undefined;
  const given = JSON.parse(released) as { values: number[]; step: number; cut_short: boolean; encoder: string };
  return new Embedding(given.values, given.step, given.cut_short, given.encoder);
}

/** `client.amber`: a text's embedding, for searching and comparing texts by meaning. */
export class Amber extends Model {
  /** @internal */
  constructor(around: Surroundings) {
    super('amber', around);
  }

  /**
   * A text's vector.
   *
   * The library rounds a vector and adds a little noise to it before it hands it over, which
   * protects this device's key, and it hands over one vector a text: the same text again
   * gives the same vector, from this device: nothing is sent, and no session is opened for it.
   *
   * Resolves to `undefined` when the reply could not be used: that is not an error. Asking
   * again gives the same answer and sends nothing; the text goes again by itself after this
   * device's key has been changed.
   *
   * This device never changes its encoder by itself. When the service has only another one
   * left, this throws `ReleaseError`; `client.device.setUp({ models: ['amber'] })` goes over
   * to it. From then on every new vector is the new encoder's, a search question's too, so
   * embed the whole collection again before you search it. A release whose vectors may not leave the device throws `UnusableError` before a key is made or a session asked for.
   */
  embed(text: string, options: { session?: Session } = {}): Promise<Embedding | undefined> {
    return this.during(async () => {
      // A text sent before is known here: no session, and so no machine, for it.
      const [known, before] = options.session ? [false] : await this.looked<[boolean, string?]>((device) => device.known(text));
      if (known) return embeddingOf(before);
      const session = options.session ?? (await this.session());
      return embeddingOf(await this.request((device) => device.embed(session.json(), text)));
    });
  }

  /**
   * This is for a person who decides that one text is worth it, and never for a loop or a job
   * that runs by itself: the service learns from it that its earlier reply to this text could
   * not be used.
   *
   * Sends one text again that got no vector. `embed` does not: it resolves to `undefined`
   * until this device's key has been changed, and then sends the text again by itself. Any
   * other text throws `UnusableError`.
   */
  embedAgainByHand(text: string, options: { session?: Session } = {}): Promise<Embedding | undefined> {
    return this.during(async () => {
      const session = options.session ?? (await this.again((device) => device.checkEmbedAgain(text)));
      return embeddingOf(await this.request((device) => device.embedAgainByHand(session.json(), text)));
    });
  }
}
