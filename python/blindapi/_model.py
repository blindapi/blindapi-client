"""What every model's namespace has: the device for the model, and sessions with it."""

from __future__ import annotations

from typing import Callable, Optional, TypeVar

from blindapi import _native
from blindapi._display import Display, shown
from blindapi._native import Session
from blindapi.errors import KeyRetiredError, NotSetUpError, RefusedError

T = TypeVar("T")


class Model:
    #: The model's name without its number, as the service's calls name it.
    model: str

    def __init__(
        self,
        device: _native.Device,
        first_run: Optional[Callable[..., None]] = None,
        on_session: Optional[Callable[[Session], None]] = None,
        opened: Optional[Callable[[Session, str], None]] = None,
        answered: Optional[Callable[[str], None]] = None,
        *,
        model: Optional[str] = None,
        mended: Optional[Callable[[str, str], bool]] = None,
        display: Optional[Display] = None,
    ):
        if model is not None:
            self.model = model
        self._device = device
        self._first_run = first_run
        self._on_session = on_session
        self._opened = opened
        self._told_answered = answered
        self._mended = mended
        self._display = display or Display()

    def _set_up_if_new(self) -> None:
        """A device that was never set up for this model is set up now, by itself: the
        model's files fetched and checked, and the device's keys for it made here and sent
        if the service does not hold them. The client's ``on_set_up`` hears of each stage.

        A key that was retired is renewed here in the same way.
        """
        if self._first_run is not None:
            self._first_run(self.model)

    def _checked(self, check: Callable[[], None], hopeless: Callable[[], bool] = lambda: False) -> Session:
        """The session for a request whose caller gave none, once ``check`` has passed
        (:meth:`_looked`). A session may start a machine, so what the device can refuse by
        itself is refused before one is asked for."""
        self._looked(check, hopeless)
        return self.session()

    def _again(self, check: Callable[[], None]) -> Session:
        """The session for a call by hand whose caller gave none, once ``check`` has passed.
        A device that is not set up has sent nothing before, so it is not set up for this."""
        return self._checked(check, hopeless=lambda: True)

    def _looked(self, look: Callable[[], T], hopeless: Callable[[], bool] = lambda: False) -> T:
        """What ``look`` gives: the library's own look at what the caller gave, with nothing
        sent. On a device that is not set up for this model yet it is set up first, unless
        ``hopeless`` says that the look is known to fail then too, so that no keys are made
        and sent for it; on one that is, the look comes before a key is renewed."""
        try:
            self._device.release()
        except KeyRetiredError:
            pass
        except NotSetUpError:
            if not hopeless():
                self._set_up_if_new()
        return look()

    def _answered(self) -> None:
        """A request of this model's was answered: the device looks after its keys."""
        if self._told_answered is not None:
            self._told_answered(self.model)

    @property
    def release(self) -> str:
        """The release of the model this device is set up for, such as ``scribe-1``."""
        return self._device.release()

    @shown
    def session(
        self,
        on_update: Optional[Callable[[Session], None]] = None,
        *,
        wait: bool = True,
    ) -> Session:
        """A session with this model: a new one, or this device's open one.

        With ``wait`` (the default) this returns when requests can be sent, which can
        take a while the first time; ``on_update`` hears of every
        change on the way (without it the client's ``on_session`` does; the same lines go
        to the ``blindapi.session`` logger at INFO either way), and ``Session.describe()`` words
        one for a person: the first line of a session that waits for a machine to start
        says what that wait is. A session
        that fails on the way raises ``ServerError``; asking again is allowed (after a while, where it is a
        ``CapacityError``: the service had no machine for it). A device has one session at a
        time for each kind of model: while one with another model of the same kind is open this
        raises ``RefusedError`` with the code ``session_open``, and that one is to be ended first.
        An account has as many as the service allows (``too_many_sessions`` past that).

        Nothing has to be set up first: on a device that was never set up for this model
        this runs the set-up itself (the client's ``on_set_up`` hears its progress), which
        the first time means making this device's keys and sending them.
        """
        self._set_up_if_new()
        tell = self._display.heard_by(on_update or self._on_session)
        ask = self._device.open_session if not wait else lambda: self._device.session(tell)
        try:
            session = ask()
        except RefusedError as refused:
            # The service has no keys of this device any more, or only ones for what was before:
            # new ones are made and sent, once, and the session is asked for again. Which
            # refusals those are, and how often, is the library's to say.
            if self._mended is None or not self._mended(self.model, refused.code):
                raise
            session = ask()
        # The client ends a session it opened when it is closed or the program ends.
        if self._opened is not None:
            self._opened(session, self.model)
        return session

    def __repr__(self) -> str:
        fast = "" if self.model == type(self).model else ".fast"
        return f"{type(self).__name__}(){fast}"
