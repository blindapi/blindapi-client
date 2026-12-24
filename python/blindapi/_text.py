"""What the models that read a text share: a text in, what was found in it out, and with
it any stretch of the text that could not be checked."""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from typing import Callable, Optional

from blindapi._display import shown
from blindapi._model import Model
from blindapi._native import Session


@dataclass(frozen=True)
class Span:
    """A stretch of the text that was found: ``text[span.start:span.end]``, and what kind
    it is (for Tacet ``first_name``, ``phone_number``, ``email``, ...; for Heron one of
    ``blindapi.heron.ENTITY_TYPES``)."""

    start: int
    end: int
    label: str


@dataclass(frozen=True)
class Unchecked:
    """A stretch of the text that could not be checked: ``text[start:end]``. Nothing is
    known about it. Treat it as you would a finding."""

    start: int
    end: int


@dataclass(frozen=True)
class TextProgress:
    """How far a text has got: ``answered`` of its ``parts`` have come back."""

    answered: int
    parts: int


@dataclass(frozen=True)
class Found:
    """What was found in a text, and what could not be checked.

    A text is checked in parts, and a part whose reply cannot be used leaves its stretch of
    the text unchecked: ``complete`` is then false, ``unchecked`` lists the stretches, and
    ``redacted`` has ``[unchecked]`` in their place. An unchecked stretch is not free of
    findings: nobody looked. Asking again gives the same result and sends nothing; the text
    goes again by itself after this device's key has been changed.
    """

    #: The stretches that were found, in order.
    spans: tuple[Span, ...]
    #: The stretches nobody checked. Empty when ``complete``.
    unchecked: tuple[Unchecked, ...]
    #: Whether every part of the text was checked.
    complete: bool
    #: The text with every span replaced by its kind in brackets (``[email]``) and every
    #: unchecked stretch by ``[unchecked]``: what is safe to pass on.
    redacted: str = field(repr=False)
    #: How many parts the text was sent in.
    parts: int = field(repr=False)

    @property
    def clean(self) -> bool:
        """Whether the whole text was checked and nothing was found in it. False whenever
        any of it is unchecked."""
        return self.complete and not self.spans

    @classmethod
    def _from_json(cls, text: str) -> Found:
        given = json.loads(text)
        return cls(
            spans=tuple(Span(**span) for span in given["spans"]),
            unchecked=tuple(Unchecked(**stretch) for stretch in given["unchecked"]),
            complete=given["complete"],
            redacted=given["redacted"],
            parts=given["parts"],
        )


class TextModel(Model):
    """A model that reads a text: ``find`` is the whole of it."""

    @shown
    def find(
        self,
        text: str,
        on_progress: Optional[Callable[[TextProgress], None]] = None,
        *,
        session: Optional[Session] = None,
    ) -> Found:
        """Read a text and say what was found in it.

        Returns ``Found``: the spans, with places as Python indexes the string, and what
        could not be checked. Read ``found.complete`` before taking ``found.spans`` for the
        whole answer, or use ``found.redacted``, which marks what was not checked.

        ``on_progress`` hears how far the text has got. ``session`` is the session to use;
        without it the account's open one is, and is waited for. A text too long for one
        call raises ``UnusableError`` before a session is asked for or any of the text is
        sent: send it as several texts. A
        network or server failure raises, and the text may be sent again after it.
        """
        tell = None
        if on_progress is not None:
            tell = self._display.heard_by(lambda answered, parts: on_progress(TextProgress(answered, parts)))
        # A result that was incomplete before is on this device: no session, and so no machine.
        found = self._looked(lambda: self._device.known_text(text)) if session is None else None
        if found is None:
            found = self._device.text(session or self.session(), text, tell)
            self._answered()
        return Found._from_json(found)

    @shown
    def find_again_by_hand(
        self,
        text: str,
        on_progress: Optional[Callable[[TextProgress], None]] = None,
        *,
        session: Optional[Session] = None,
    ) -> Found:
        """This is for a person who decides that one text is worth it, and never for a loop or
        a job that runs by itself: the service learns from it that its earlier reply to this
        text could not be used.

        Sends one text again, the whole of it, whose result was incomplete. ``find`` does
        not: it gives the same incomplete result until this device's key has been changed,
        and then sends the text again by itself. Any other text raises ``UnusableError``.
        The rest is as in ``find``.
        """
        tell = None
        if on_progress is not None:
            tell = self._display.heard_by(lambda answered, parts: on_progress(TextProgress(answered, parts)))
        found = self._device.text_again_by_hand(
            session or self._again(lambda: self._device.check_text_again(text)), text, tell
        )
        self._answered()
        return Found._from_json(found)
