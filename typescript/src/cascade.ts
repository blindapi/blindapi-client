// Cascade: sorts a text into labels of your own.
//
// You teach it a set of labels once, each with a sentence that describes it and, if you have
// them, a few example texts. From then on `client.cascade.classify(name, text)` resolves to
// the label a text belongs to. The texts are read and encrypted on this device, the service
// computes on them without seeing them, and the replies are opened here.
//
// What comes back is a label, in your own words. The numbers the label is decided from stay
// inside the library on this device: no call returns a score, a confidence or an embedding.

import { Model } from './sessions.js';
import type { Session, Surroundings } from './sessions.js';
import { hearing } from './text.js';
import type { TextProgress } from './text.js';

/** One label to teach: your word for it, a sentence that describes it, and texts that are
 * examples of it. Give a description, examples, or both. */
export interface Label {
  label: string;
  description?: string;
  examples?: string[];
}

/** What came of teaching a set of labels. */
export interface Taught {
  /** The labels, in the order given. */
  labels: string[];
  /** For each label, how many texts it was taught with (its description counts as one). */
  taught: number[];
  /** Texts whose reply could not be used. They taught nothing. Do not teach again because
   * of them. */
  dropped: number;
  /** How many texts were longer than the model reads and taught from their beginning alone. */
  textsCutShort: number;
  /** @deprecated The old name of `textsCutShort`, kept for one version. */
  cutShort: number;
  /** Whether the device now holds the labels. False when some label was left with no text
   * at all; whatever was held under the name before is then still there. */
  kept: boolean;
}

/** What a text was sorted as: labels, best first. */
export interface Sorted {
  /** The text's label. */
  label: string;
  /** The labels after it, in order, when more than one was asked for. */
  next: string[];
  /** Whether the text was longer than the model reads and was sorted by its beginning. */
  cutShort: boolean;
}

function sortedOf(sorted: string | undefined): Sorted | undefined {
  if (sorted === undefined) return undefined;
  const given = JSON.parse(sorted) as { label: string; next: string[]; cut_short: boolean };
  return { label: given.label, next: given.next, cutShort: given.cut_short };
}

/**
 * `client.cascade`: sorts a text into labels of your own.
 *
 * `teach(name, labels)` once, then `classify(name, text)` for every text. The labels are
 * kept on this device under `name` and are never sent anywhere.
 */
export class Cascade extends Model {
  /** The fast one of the two models offered for this job, with the same calls. The two read
   * a text differently, so labels are taught to each: a set taught with one is not known to
   * the other. */
  readonly fast!: Omit<Cascade, 'fast'>;

  /** @internal */
  constructor(around: Surroundings, model = 'cascade') {
    super(model, around);
    if (model === 'cascade') this.fast = new Cascade(around, 'cascade-fast');
  }

  /**
   * Teach a set of labels and keep it on this device as `name` (lower-case letters, digits,
   * `-` and `_`). Every description and example is sent through the model once, encrypted.
   *
   * Resolves to a `Taught`. Read `taught.kept`: when a label was left with no text whose
   * reply could be used, nothing is kept. A set kept under the name before is replaced only
   * by a whole new one. Fewer than two labels, a label twice, or a label with neither a
   * description nor an example throws `UnusableError` before a session is asked for or any of
   * them is sent (the first use of the model sets the device up first). A network or
   * server failure rejects, and the labels may be taught again after it.
   */
  teach(
    name: string,
    labels: Label[],
    options: { onProgress?: (progress: TextProgress) => void; session?: Session } = {},
  ): Promise<Taught> {
    return this.during(async () => {
      const given = JSON.stringify(
        labels.map((label) => ({ label: label.label, description: label.description ?? '', examples: label.examples ?? [] })),
      );
      const session = options.session ?? (await this.checked((device) => device.checkTeach(name, given)));
      const taught = JSON.parse(await this.request<string>((device) => device.teach(session.json(), name, given, hearing(this.around.devices, options.onProgress)))) as { labels: string[]; taught: number[]; dropped: number; cut_short: number; kept: boolean };
      return { labels: taught.labels, taught: taught.taught, dropped: taught.dropped, textsCutShort: taught.cut_short, cutShort: taught.cut_short, kept: taught.kept };
    });
  }

  /**
   * Sort a text into the labels taught as `name`.
   *
   * Resolves to a `Sorted`: the text's label, and in `next` the labels after it in order
   * when `most` asks for more than one (three in all at the most). Resolves to `undefined`
   * when the reply could not be used: that is not an error. Asking again gives the same answer
   * and sends nothing; the text goes again by itself after this device's key has been
   * changed. Labels that were never taught, or were taught with the other of the two models,
   * throw `NotSetUpError` before a session is asked for or anything is sent.
   */
  classify(name: string, text: string, options: { most?: number; session?: Session } = {}): Promise<Sorted | undefined> {
    return this.during(async () => {
      // A text that got no label before is known here: no session, and so no machine, for it.
      const known =
        !options.session &&
        (await this.looked<boolean>(
          (device) => device.knownToHaveNoLabel(name, text),
          async () => (await this.labels(name)) === undefined,
        ));
      if (known) return undefined;
      const session = options.session ?? (await this.session());
      return sortedOf(await this.request((device) => device.classify(session.json(), name, text, options.most ?? 1)));
    });
  }

  /**
   * This is for a person who decides that one text is worth it, and never for a loop or a job
   * that runs by itself: the service learns from it that its earlier reply to this text could
   * not be used.
   *
   * Sends one text again that got no label. `classify` does not: it resolves to `undefined`
   * until this device's key has been changed, and then sends the text again by itself. Any
   * other text throws `UnusableError`. The rest is as in `classify`.
   */
  classifyAgainByHand(name: string, text: string, options: { most?: number; session?: Session } = {}): Promise<Sorted | undefined> {
    return this.during(async () => {
      const session = options.session ?? (await this.again((device) => device.checkClassifyAgain(name, text)));
      return sortedOf(await this.request((device) => device.classifyAgainByHand(session.json(), name, text, options.most ?? 1)));
    });
  }

  /** The labels taught as `name`, in the order they were given, or `undefined` when none
   * were. */
  labels(name: string): Promise<string[] | undefined> {
    return this.device((device) => device.labels(name));
  }

  /** Forget the labels taught as `name`. */
  forget(name: string): Promise<void> {
    return this.device((device) => device.forget(name));
  }
}
