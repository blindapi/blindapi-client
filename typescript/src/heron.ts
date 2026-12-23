// Heron: finds the named entities in a text, each with its type.
//
// The text is read and encrypted on this device, the service computes on it without seeing
// it, and the replies are opened here. `client.heron.find(text)` gives back the entities
// and, with them, any stretch of the text that could not be checked: that is never the same
// as a stretch with no entity in it.

import type { Surroundings } from './sessions.js';
import { TextModel } from './text.js';

/** What an entity can be, in alphabetical order: the `label` of every span Heron finds is
 * one of these. */
export const ENTITY_TYPES = ['art', 'building', 'event', 'location', 'organization', 'other', 'person', 'product'] as const;

/** What an entity can be. */
export type EntityType = (typeof ENTITY_TYPES)[number];

/**
 * `client.heron`: finds the named entities in a text.
 *
 * `find(text)` resolves to a `Found<EntityType>`; each of its `spans` is an entity,
 * `text.slice(span.start, span.end)`, and its `label` is an `EntityType`. A stretch listed
 * in `found.unchecked` was read by nobody: it may hold entities, and `found.clean` is false
 * whenever there is one.
 */
export class Heron extends TextModel<EntityType> {
  /** The fast one of the two models offered for this job, with the same calls:
   * `client.heron.fast.find(text)`. */
  readonly fast: TextModel<EntityType>;

  /** @internal */
  constructor(around: Surroundings) {
    super('heron', around);
    this.fast = new TextModel<EntityType>('heron-fast', around);
  }
}
