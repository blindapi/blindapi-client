"""Cascade: sorts a text into labels of your own.

You teach it a set of labels once, each with a sentence that describes it and, if you have
them, a few example texts. From then on ``client.cascade.classify(name, text)`` gives back
the label a text belongs to. The texts are read and encrypted on this device, the service
computes on them without seeing them, and the replies are opened here.

What comes back is a label, in your own words. The numbers the label is decided from stay
inside the library on this device: no call returns a score, a confidence or an embedding.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from typing import Callable, Iterable, Mapping, Optional, Sequence, Union

from blindapi._display import shown
from blindapi._model import Model
from blindapi._native import Session
from blindapi._text import TextProgress

__all__ = ["Cascade", "Label", "Sorted", "Taught", "TextProgress"]


@dataclass(frozen=True)
class Label:
    """One label to teach: your word for it, a sentence that describes it, and texts that
    are examples of it. Give a description, examples, or both."""

    label: str
    description: str = ""
    examples: Sequence[str] = ()


@dataclass(frozen=True)
class Taught:
    """What came of teaching a set of labels."""

    #: The labels, in the order given.
    labels: tuple[str, ...]
    #: For each label, how many texts it was taught with (its description counts as one).
    taught: tuple[int, ...]
    #: Texts whose reply could not be used. They taught nothing. Do not teach again
    #: because of them.
    dropped: int
    #: How many texts were longer than the model reads and taught from their beginning alone.
    texts_cut_short: int
    #: Whether the device now holds the labels. False when some label was left with no
    #: text at all; whatever was held under the name before is then still there.
    kept: bool

    @property
    def cut_short(self) -> int:
        """The old name of ``texts_cut_short``, kept for one version: use that one."""
        return self.texts_cut_short


@dataclass(frozen=True)
class Sorted:
    """What a text was sorted as: labels, best first."""

    #: The text's label.
    label: str
    #: The labels after it, in order, when more than one was asked for.
    next: tuple[str, ...]
    #: Whether the text was longer than the model reads and was sorted by its beginning.
    cut_short: bool


def _sorted(sorted_: Optional[str]) -> Optional[Sorted]:
    if sorted_ is None:
        return None
    given = json.loads(sorted_)
    return Sorted(label=given["label"], next=tuple(given["next"]), cut_short=given["cut_short"])


def _as_given(label: Union[Label, Mapping]) -> dict:
    if isinstance(label, Label):
        label = {
            "label": label.label,
            "description": label.description,
            "examples": label.examples,
        }
    known = {"label", "description", "examples"}
    if not isinstance(label, Mapping) or not set(label) <= known or "label" not in label:
        raise ValueError(
            "a label is a Label, or a mapping with label and description or examples"
        )
    examples = label.get("examples") or ()
    if isinstance(examples, str):
        raise ValueError("examples is a list of texts, not one text")
    return {
        "label": str(label["label"]),
        "description": str(label.get("description") or ""),
        "examples": [str(example) for example in examples],
    }


class Cascade(Model):
    """``client.cascade``: sorts a text into labels of your own.

    ``teach(name, labels)`` once, then ``classify(name, text)`` for every text. The labels
    are kept on this device under ``name`` and are never sent anywhere.
    """

    model = "cascade"
    #: The fast one of the two models offered for this job, with the same calls. The two
    #: read a text differently, so labels are taught to each: a set taught with one is not
    #: known to the other.
    fast: "Cascade"

    @shown
    def teach(
        self,
        name: str,
        labels: Iterable[Union[Label, Mapping]],
        on_progress: Optional[Callable[[TextProgress], None]] = None,
        *,
        session: Optional[Session] = None,
    ) -> Taught:
        """Teach a set of labels and keep it on this device as ``name`` (lower-case
        letters, digits, ``-`` and ``_``). Every description and example is sent through
        the model once, encrypted.

        Returns ``Taught``. Read ``taught.kept``: when a label was left with no text whose
        reply could be used, nothing is kept. A set kept under the name before is replaced
        only by a whole new one. Fewer than two labels, a label twice, or a label with
        neither a description nor an example raises ``UnusableError`` before a session is
        asked for or anything is sent. A network or server failure raises, and the labels may be taught again
        after it.
        """
        given = json.dumps([_as_given(label) for label in labels])
        tell = None
        if on_progress is not None:
            tell = lambda answered, parts: on_progress(  # noqa: E731
                TextProgress(answered, parts)
            )
        taught = json.loads(
            self._device.teach(
                session or self._checked(lambda: self._device.check_teach(name, given)),
                name,
                given,
                tell,
            )
        )
        self._answered()
        return Taught(
            labels=tuple(taught["labels"]),
            taught=tuple(taught["taught"]),
            dropped=taught["dropped"],
            texts_cut_short=taught["cut_short"],
            kept=taught["kept"],
        )

    @shown
    def classify(
        self,
        name: str,
        text: str,
        *,
        most: int = 1,
        session: Optional[Session] = None,
    ) -> Optional[Sorted]:
        """Sort a text into the labels taught as ``name``.

        Returns ``Sorted``: the text's label, and in ``next`` the labels after it in order
        when ``most`` asks for more than one (three in all at the most). Returns ``None``
        when the reply could not be used: that is not an error. Asking again gives the same
        answer and sends nothing; the text goes again by itself after this device's key has
        been changed. Labels that were never taught, or were taught with the
        other of the two models, raise ``NotSetUpError`` before a session is asked for or
        anything is sent.
        """
        # A text that got no label before is known here: no session, and so no machine, for it.
        if session is None:
            known = self._looked(
                lambda: self._device.known_to_have_no_label(name, text),
                hopeless=lambda: self.labels(name) is None,
            )
            if known:
                return None
        sorted_ = self._device.classify(session or self.session(), name, text, most)
        self._answered()
        return _sorted(sorted_)

    @shown
    def classify_again_by_hand(
        self,
        name: str,
        text: str,
        *,
        most: int = 1,
        session: Optional[Session] = None,
    ) -> Optional[Sorted]:
        """This is for a person who decides that one text is worth it, and never for a loop or
        a job that runs by itself: the service learns from it that its earlier reply to this
        text could not be used.

        Sends one text again that got no label. ``classify`` does not: it gives ``None``
        until this device's key has been changed, and then sends the text again by itself.
        Any other text raises ``UnusableError``. The rest is as in ``classify``.
        """
        sorted_ = self._device.classify_again_by_hand(
            session or self._again(lambda: self._device.check_classify_again(name, text)), name, text, most
        )
        self._answered()
        return _sorted(sorted_)

    def labels(self, name: str) -> Optional[tuple[str, ...]]:
        """The labels taught as ``name``, in the order they were given, or ``None`` when
        none were."""
        labels = self._device.labels(name)
        return None if labels is None else tuple(labels)

    def forget(self, name: str) -> None:
        """Forget the labels taught as ``name``."""
        self._device.forget(name)
