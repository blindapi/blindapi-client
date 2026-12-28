"""Plain data the client hands back: progress of the first run, and usage."""

from __future__ import annotations

import json
from dataclasses import dataclass
from typing import Iterable, Mapping, Optional, Sequence, Union

from blindapi import _native


class Vault:
    """The values a task may type, and the sites each saved login belongs to.

    ``values`` maps keys such as ``email``, ``name.given`` or ``login.acme.password`` to
    their values, in the order given. ``sites`` says which domains a saved login is for:
    ``{"acme": ["acme.example"]}`` lets ``login.acme.*`` be used on ``acme.example`` and
    hosts under it, and nowhere else.

    Its values are in no ``repr``.
    """

    def __init__(
        self,
        values: Union[Mapping[str, str], Iterable[tuple[str, str]]],
        *,
        sites: Optional[Mapping[str, Sequence[str]]] = None,
    ):
        pairs = values.items() if isinstance(values, Mapping) else values
        self._values = [(str(key), str(value)) for key, value in pairs]
        self._sites = {site: list(domains) for site, domains in (sites or {}).items()}
        _native.check_vault(self._values)

    def keys(self) -> list[str]:
        return [key for key, _ in self._values]

    def __len__(self) -> int:
        return len(self._values)

    def __repr__(self) -> str:
        return f"Vault({len(self._values)} entries)"


@dataclass(frozen=True)
class SetupProgress:
    """One thing the first run did or is doing, with the library's sentence for it.

    ``line`` is that sentence, for showing as it is (``describe()`` returns it). A caller
    is told of what has one: the megabytes of an upload every tenth of the way, not at
    every part. The first line of an upload says what the wait is: a one-time set-up for
    this device and this kind of model, with its size, and that requests after it take
    seconds.

    For a program that draws its own progress, ``stage`` is one of ``release`` (the release
    in service, in ``name``), ``fetching`` (one of the release's files, ``total`` bytes),
    ``secret_made``, ``replaces`` (only on a service from before several devices: the account
    already has keys, whose id is in ``name``, and the ones about to be sent take their
    place), ``making_keys`` (``done`` of ``total``
    keys), ``uploading`` (``done`` of ``total`` bytes) and ``ready``.

    Where the service takes a device's keys in two uploads, ``ready`` comes after the
    smaller first one, and the rest follows while the device works: ``rest`` (``done`` of
    ``total`` bytes of it) and ``whole`` (the service holds every key). Where a model's
    first request set the device up, the client's ``on_set_up`` hears of the rest twice
    only, so that nothing keeps printing once the answer is there: the ``rest`` that says
    it has started, and ``whole``. ``at_once`` says the keys went in one upload although
    two were offered, and ``name`` why.

    ``renewal`` is the next key on its way, when the one in use has been used for most of
    the requests a key is used for: why, the upload (``done`` of ``total`` bytes), and that
    the device is on it. It happens beside the device's work and needs nothing.

    ``key_retired`` says the device's secret key is used for nothing more (``name`` says
    why): too many replies under it did not pass the device's checks, or as many requests
    were sent under it as one key is used for. A new key is made and its keys sent, which
    is what follows.
    """

    stage: str
    name: Optional[str] = None
    done: Optional[int] = None
    total: Optional[int] = None
    line: str = ""

    def describe(self) -> str:
        """One line for a person: the library's own sentence (``line``)."""
        return self.line


@dataclass(frozen=True)
class SignedIn:
    """How a sign-in came out, for showing: the account and until when the sign-in lasts,
    both as the service states them. ``note`` is ``None``, or a sentence with something left
    to do: this device's sign-in from before could not be ended."""

    account: str
    expires_at: str
    note: Optional[str] = None


@dataclass(frozen=True)
class KeysHeld:
    """What the service holds of this device's keys.

    ``mine`` is whether they are this device's own. If not, this device has sent none
    yet, they are the account's one set of keys, from another device or an older version,
    and this one needs ``device.set_up()``. Where this device's own keys are gone, or the
    account holds only other devices' keys, there is nothing to show (``None``). ``whole`` is whether they are every key the model asks
    for, or the first part only: requests work either way.
    ``rest_state`` is ``None`` when no rest was sent,
    else ``uploading``, ``ready`` or ``refused``, with ``rest_sent`` of ``rest_size`` bytes
    arrived.
    """

    bundle: str
    mine: bool
    whole: bool
    rest_state: Optional[str]
    rest_sent: int
    rest_size: int


@dataclass(frozen=True)
class PageRecord:
    """A page as the service records it: sizes, times and seconds of computing, never its contents."""

    id: str
    state: str
    ciphertexts: int
    size: int
    reply_ciphertexts: int
    reply_size: Optional[int]
    #: Seconds of computing, where the service says.
    compute_seconds: Optional[float]
    created_at: str
    finished_at: Optional[str]
    #: The streams its ciphertexts carried (a ciphertext carries one or two), once it is done.
    streams: Optional[int] = None


@dataclass(frozen=True)
class Totals:
    pages: int
    ciphertexts: int
    #: Seconds of computing, where the service says.
    compute_seconds: Optional[float]
    #: The streams served: a stream is 64 tokens of a page or one part of a text.
    streams: Optional[int] = None


@dataclass(frozen=True)
class Usage:
    """What the account's pages have used: totals, and the last finished pages, newest first."""

    totals: Totals
    pages: tuple[PageRecord, ...]

    @classmethod
    def _from_json(cls, text: str) -> Usage:
        given = json.loads(text)
        return cls(
            totals=Totals(**given["totals"]),
            pages=tuple(PageRecord(**page) for page in given["pages"]),
        )
