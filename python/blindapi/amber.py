"""Amber: a text's embedding, a vector for searching and comparing texts by meaning.

``client.amber.embed(text)`` gives back the vector. The text is read and encrypted on this
device, the service computes on it without seeing it, and the reply is opened here.

A vector says about as much as its text does: whoever is given the vectors is given, near
enough, the texts. Keep them where you would keep the texts. In particular, do not send them
back to the service you kept the texts from.
"""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from typing import Optional

from blindapi._display import shown
from blindapi._model import Model
from blindapi._native import Session

__all__ = ["Amber", "Embedding"]


@dataclass(frozen=True)
class Embedding:
    """A text's vector, as it left the library: 384 whole numbers from -127 to 127 and the
    step they are counted in. Printing one shows no number of it."""

    #: The vector's numbers in steps of ``step``: small to store, and enough to compare by.
    values: tuple[int, ...] = field(repr=False)
    step: float
    #: Whether the text was longer than the model reads: this is then the vector of its
    #: beginning.
    cut_short: bool
    #: Which encoder made it: 12 hex digits, the same for every vector of one encoder. Keep it
    #: with the vector. Vectors that differ here can't be compared.
    encoder: str

    @property
    def vector(self) -> list[float]:
        """The vector as numbers: ``values`` times ``step``."""
        return [value * self.step for value in self.values]


def _embedding(released: Optional[str]) -> Optional[Embedding]:
    if released is None:
        return None
    given = json.loads(released)
    return Embedding(tuple(given["values"]), given["step"], given["cut_short"], given["encoder"])


class Amber(Model):
    """``client.amber``: a text's embedding, for searching and comparing texts by meaning."""

    model = "amber"

    @shown
    def embed(self, text: str, *, session: Optional[Session] = None) -> Optional[Embedding]:
        """A text's vector.

        The library rounds a vector and adds a little noise to it before it hands it over,
        which protects this device's key, and it hands over one vector a text: the same text
        again gives the same vector, from this device: nothing is sent, and no session is
        opened for it.

        Returns ``None`` when the reply could not be used: that is not an error. Asking again
        gives the same answer and sends nothing; the text goes again by itself after this
        device's key has been changed.

        This device never changes its encoder by itself. When the service has only another one
        left, this raises ``ReleaseError``; ``client.device.set_up(models=["amber"])`` goes
        over to it. From then on every new vector is the new encoder's, a search question's
        too, so embed the whole collection again before you search it. A release whose vectors may not leave
        the device raises ``UnusableError`` before a key is made or a session asked for.
        """
        # A text sent before is known here: no session, and so no machine, for it.
        known, released = self._looked(lambda: self._device.known(text)) if session is None else (False, None)
        if not known:
            released = self._device.embed(session or self.session(), text)
            self._answered()
        return _embedding(released)

    @shown
    def embed_again_by_hand(self, text: str, *, session: Optional[Session] = None) -> Optional[Embedding]:
        """This is for a person who decides that one text is worth it, and never for a loop or
        a job that runs by itself: the service learns from it that its earlier reply to this
        text could not be used.

        Sends one text again that got no vector. ``embed`` does not: it gives ``None`` until
        this device's key has been changed, and then sends the text again by itself. Any
        other text raises ``UnusableError``.
        """
        released = self._device.embed_again_by_hand(
            session or self._again(lambda: self._device.check_embed_again(text)), text
        )
        self._answered()
        return _embedding(released)
