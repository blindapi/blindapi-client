"""Heron: finds the named entities in a text, each with its type.

The text is read and encrypted on this device, the service computes on it without seeing
it, and the replies are opened here. ``client.heron.find(text)`` gives back the entities
and, with them, any stretch of the text that could not be checked: that is never the same
as a stretch with no entity in it.
"""

from __future__ import annotations

from typing import Literal

from blindapi._text import Found, Span, TextModel, TextProgress, Unchecked

__all__ = [
    "ENTITY_TYPES",
    "EntityType",
    "Found",
    "Heron",
    "Span",
    "TextProgress",
    "Unchecked",
]

#: What an entity can be: the ``label`` of every span Heron finds is one of these.
EntityType = Literal[
    "art",
    "building",
    "event",
    "location",
    "organization",
    "other",
    "person",
    "product",
]

#: The same as a tuple, in alphabetical order.
ENTITY_TYPES: tuple[EntityType, ...] = (
    "art",
    "building",
    "event",
    "location",
    "organization",
    "other",
    "person",
    "product",
)


class Heron(TextModel):
    """``client.heron``: finds the named entities in a text.

    ``find(text)`` returns ``Found``; each of its ``spans`` is an entity,
    ``text[span.start:span.end]``, and its ``label`` is one of ``ENTITY_TYPES``. A stretch
    listed in ``found.unchecked`` was read by nobody: it may hold entities, and
    ``found.clean`` is false whenever there is one.
    """

    model = "heron"
    #: The fast one of the two models offered for this job, with the same calls:
    #: ``client.heron.fast.find(text)``.
    fast: "Heron"
