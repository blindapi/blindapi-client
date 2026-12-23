// Tacet: finds personal and health information in a text.
//
// The text is read and encrypted on this device, the service computes on it without seeing
// it, and the replies are opened here. `client.tacet.find(text)` gives back what was found
// and, with it, any stretch of the text that could not be checked: that is never the same as
// nothing found.

import type { Surroundings } from './sessions.js';
import { TextModel } from './text.js';

export { Found } from './text.js';
export type { Span, TextProgress, Unchecked } from './text.js';

/**
 * `client.tacet`: finds personal and health information in a text.
 *
 * `find(text)` resolves to a `Found`; a span's `label` is the kind of personal information
 * (`first_name`, `phone_number`, `email`, ...). An unchecked stretch is not free of personal
 * information: treat it as you would personal information.
 */
export class Tacet extends TextModel {
  /** The fast one of the two models offered for this job, with the same calls:
   * `client.tacet.fast.find(text)`. */
  readonly fast: TextModel;

  /** @internal */
  constructor(around: Surroundings) {
    super('tacet', around);
    this.fast = new TextModel('tacet-fast', around);
  }
}
