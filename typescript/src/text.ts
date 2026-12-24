// What the models that read a text share: a text in, what was found in it out, and with it
// any stretch of the text that could not be checked.

import { Model } from './sessions.js';
import type { Devices } from './native.js';
import type { Session, Surroundings } from './sessions.js';

/** A stretch of the text that was found: `text.slice(span.start, span.end)`, and what kind
 * it is (for Tacet `first_name`, `phone_number`, `email`, ...; for Heron an `EntityType`). */
export interface Span<Label extends string = string> {
  start: number;
  end: number;
  label: Label;
}

/** A stretch of the text that could not be checked: `text.slice(start, end)`. Nothing is
 * known about it. Treat it as you would a finding. */
export interface Unchecked {
  start: number;
  end: number;
}

/** How far a text has got: `answered` of its `parts` have come back. */
export interface TextProgress {
  answered: number;
  parts: number;
}

/**
 * What was found in a text, and what could not be checked.
 *
 * A text is checked in parts, and a part whose reply cannot be used leaves its stretch of
 * the text unchecked: `complete` is then false, `unchecked` lists the stretches, and
 * `redacted` has `[unchecked]` in their place. An unchecked stretch is not free of
 * findings: nobody looked. Asking again gives the same result and sends nothing; the text
 * goes again by itself after this device's key has been changed.
 */
export class Found<Label extends string = string> {
  /** The stretches that were found, in order. */
  readonly spans: Span<Label>[];
  /** The stretches nobody checked. Empty when `complete`. */
  readonly unchecked: Unchecked[];
  /** Whether every part of the text was checked. */
  readonly complete: boolean;
  /** The text with every span replaced by its kind in brackets (`[email]`) and every
   * unchecked stretch by `[unchecked]`: what is safe to pass on. */
  readonly redacted: string;
  /** How many parts the text was sent in. */
  readonly parts: number;

  /** @internal */
  constructor(given: { spans: Span<Label>[]; unchecked: Unchecked[]; complete: boolean; redacted: string; parts: number }) {
    this.spans = given.spans;
    this.unchecked = given.unchecked;
    this.complete = given.complete;
    this.redacted = given.redacted;
    this.parts = given.parts;
  }

  /** Whether the whole text was checked and nothing was found in it. False whenever any of
   * it is unchecked. */
  get clean(): boolean {
    return this.complete && this.spans.length === 0;
  }
}

/** @internal The caller's callback, as the module calls it. */
export function hearing(devices: Devices, tell?: (progress: TextProgress) => void): ((answered: number, parts: number) => void) | undefined {
  return tell && devices.settled((answered: number, parts: number) => tell({ answered, parts }));
}

/** A model that reads a text: `find` is the whole of it. */
export class TextModel<Label extends string = string> extends Model {
  /** @internal */
  constructor(model: string, around: Surroundings) {
    super(model, around);
  }

  /**
   * Read a text and say what was found in it.
   *
   * Resolves to a `Found`: the spans, with places as JavaScript indexes the string, and what
   * could not be checked. Read `found.complete` before taking `found.spans` for the whole
   * answer, or use `found.redacted`, which marks what was not checked.
   *
   * `onProgress` hears how far the text has got. `session` is the session to use; without
   * it the account's open one is, and is waited for. A text too long for one call throws
   * `UnusableError` before a session is asked for or any of the text is sent: send it as
   * several texts. A network or server failure rejects, and the text may be sent again after
   * it.
   */
  find(
    text: string,
    options: { onProgress?: (progress: TextProgress) => void; session?: Session } = {},
  ): Promise<Found<Label>> {
    return this.during(() => this.#find(text, options));
  }

  async #find(text: string, options: { onProgress?: (progress: TextProgress) => void; session?: Session }): Promise<Found<Label>> {
    // A result that was incomplete before is on this device: no session, and so no machine.
    let found = options.session ? undefined : await this.looked<string | undefined>((device) => device.knownText(text));
    if (found === undefined) {
      const session = options.session ?? (await this.session());
      // The whole of it is the library's: every part sealed, counted under the key, sent and
      // opened, in order, and the parts that could not be used left as unchecked.
      found = await this.request<string>((device) => device.text(session.json(), text, hearing(this.around.devices, options.onProgress)));
    }
    return new Found<Label>(JSON.parse(found));
  }

  /**
   * This is for a person who decides that one text is worth it, and never for a loop or a job
   * that runs by itself: the service learns from it that its earlier reply to this text could
   * not be used.
   *
   * Sends one text again, the whole of it, whose result was incomplete. `find` does not: it
   * gives the same incomplete result until this device's key has been changed, and then
   * sends the text again by itself. Any other text throws `UnusableError`. The rest is as in
   * `find`.
   */
  findAgainByHand(
    text: string,
    options: { onProgress?: (progress: TextProgress) => void; session?: Session } = {},
  ): Promise<Found<Label>> {
    return this.during(async () => {
      const session = options.session ?? (await this.again((device) => device.checkTextAgain(text)));
      const found = await this.request<string>((device) => device.textAgainByHand(session.json(), text, hearing(this.around.devices, options.onProgress)));
      return new Found<Label>(JSON.parse(found));
    });
  }
}
