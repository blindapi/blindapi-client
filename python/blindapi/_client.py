"""The client a developer makes: an account on the service, this device, and a namespace a model."""

from __future__ import annotations

import atexit
import logging
import os
import socket
import sys
import threading
import time
import weakref
from pathlib import Path
from typing import Callable, Literal, Optional, Sequence, Union

from blindapi import _native
from blindapi._display import Display, shown
from blindapi._native import Session, SignInOffer
from blindapi.errors import (
    BlindAPIError,
    KeyRetiredError,
    NotFoundError,
    NotSetUpError,
    NotSignedInError,
    UnusableError,
)
from blindapi.amber import Amber
from blindapi.cascade import Cascade
from blindapi.heron import Heron
from blindapi.scribe import Scribe
from blindapi.store import Store
from blindapi.tacet import Tacet
from blindapi.types import KeysHeld, SetupProgress, SignedIn, Usage

#: The package's loggers. The Rust library's own lines (each stage of a set-up, each change
#: of a session, every request) come under these two names and ``blindapi.http``; what the
#: package adds is one line a session it opened (when it ends and how to end it now).
log = logging.getLogger("blindapi.setup")
session_log = logging.getLogger("blindapi.session")

Transport = Callable[[str, str, list, Optional[bytes], int], tuple[int, list, bytes]]
"""Sends one request for the client: called with ``(method, url, headers, body,
timeout_seconds)`` (``headers`` a list of ``(name, value)``), it returns ``(status, headers,
body)`` whatever the status and raises when the request got no answer. It follows no
redirect and adds nothing of its own: a storage link accepts exactly the request it was
made for."""


#: The models this library has, by the names the service's calls give them. The fast one of
#: a job is a model of its own name.
_MODELS = (
    Scribe.model,
    Tacet.model,
    f"{Tacet.model}-fast",
    Heron.model,
    f"{Heron.model}-fast",
    Cascade.model,
    f"{Cascade.model}-fast",
    Amber.model,
)


class _Home:
    def __repr__(self) -> str:
        return "$BLINDAPI_HOME or ~/.blindapi"


DEFAULT_HOME = _Home()


def _tell(on_progress: Optional[Callable[[SetupProgress], None]]):
    if on_progress is None:
        return None
    return lambda stage, name, done, total, line: on_progress(
        SetupProgress(stage, name, done, total, line)
    )


def _is_set_up(device: _native.Device) -> bool:
    try:
        device.release()
    except KeyRetiredError:
        return True
    except NotSetUpError:
        return False
    return True


class RestUpload:
    """What goes to the service beside the device's work, on a thread of its own: the rest
    of a device's keys, and the next key's keys when the one in use is due for renewal.

    Where the service takes a device's keys in two uploads, ``device.set_up()`` returns
    after the smaller first one and starts this. Requests do not wait for it. A program that
    ends before it does ends its session; where it asked to see its progress it stays until
    this is through (Ctrl-C ends that wait at once), and elsewhere it doesn't. Whatever has
    arrived stays, and the next ``set_up`` carries on.

    ``outcome`` is ``None`` while it runs, then one of ``arrived``, ``not_needed``,
    ``gone`` (the account's keys are no longer this device's), ``refused`` (the service
    could not use the rest twice, or it did not get there however often it was sent;
    ``device.send_rest(again=True)`` tries once more), ``taken`` or ``stopped``. ``error`` is
    what stopped it otherwise: a connection lost, say.
    """

    #: What comes first when the models' outcomes differ.
    _ORDER = ("gone", "refused", "taken", "arrived", "not_needed")

    def __init__(
        self,
        natives: Sequence[_native.Device],
        on_progress: Optional[Callable[[SetupProgress], None]],
        again: bool,
        named: bool = True,
        renew: bool = False,
        ends_session: bool = True,
        display: Optional[Display] = None,
    ):
        self._display = display or Display()
        self._natives = list(natives)
        #: Whether the client's session is ended with the program (``end_session_at_exit``).
        self._ends_session = ends_session
        #: Whether the keys are renewed first; the rest is then the new key's.
        self._renew = renew
        #: Whether these are models the client set up, or every model there is.
        self._named = named
        self.outcome: Optional[str] = None
        self.detail: Optional[str] = None
        self.error: Optional[BaseException] = None
        self._thread = threading.Thread(
            target=self._run, args=(_tell(on_progress), again), daemon=True
        )
        _uploads.add(self)
        self._thread.start()

    def _run(self, tell, again: bool) -> None:
        try:
            found, not_set_up = [], None
            sent = set()
            for native in self._natives:
                # Models that do the same kind of work share a key, and so its rest.
                if native.key_class in sent:
                    continue
                try:
                    if self._renew:
                        native.renew(tell)
                    found.append(native.send_rest(tell, again))
                    sent.add(native.key_class)
                except NotSetUpError as error:
                    # In a program that set no model up: the ones set up before.
                    if self._named:
                        raise
                    not_set_up = not_set_up or error
            if not found and not_set_up is not None:
                raise not_set_up
        except KeyboardInterrupt:
            self.outcome = "stopped"
        except BaseException as error:  # noqa: BLE001 - kept for whoever asks: wait() raises it
            self.error = error
        else:
            found.sort(key=lambda pair: self._ORDER.index(pair[0]))
            self.outcome, self.detail = found[0] if found else ("not_needed", None)

    @property
    def done(self) -> bool:
        return not self._thread.is_alive()

    def wait(self, timeout: Optional[float] = None) -> Optional[str]:
        """Wait for it to end and return its outcome (``None`` if ``timeout`` seconds
        passed first). What stopped it, if anything did, is raised here."""
        self._thread.join(timeout)
        if self.error is not None:
            raise self.error
        return self.outcome

    def stop(self, timeout: Optional[float] = None) -> None:
        """Stop it at its next request. What has arrived stays."""
        if not self.done:
            for native in self._natives:
                native.stop_rest()
            self._thread.join(timeout)

    def __repr__(self) -> str:
        return f"RestUpload({self.outcome or ('running' if not self.done else 'failed')})"


def _quietly(tell: Callable[[SetupProgress], None]) -> Callable[[SetupProgress], None]:
    """The rest of the keys for a caller who did not ask to watch it: said once when it
    starts and once when the service holds every key, so that nothing keeps printing over
    a prompt once the answer is there. What is between is the Rust library's to log, at
    DEBUG (``blindapi.setup``), and this says none of it again."""

    def heard(progress: SetupProgress) -> None:
        # The first line of an upload says that it has started and needs nothing.
        if progress.stage not in ("rest", "renewal") or not progress.done:
            tell(progress)

    return heard


def _show_offer(offer: SignInOffer) -> None:
    """A sign-in's address and code for a caller who gave nothing to show them with: written
    to standard error, as a prompt and not a log record, since the person has to act on
    them and a sign-in is never wanted in a log that is kept or passed on. It is the one
    thing the package writes by itself."""
    print(
        "To sign this device in, open %s in a browser, on this computer or any other, and "
        "sign in there. The page shows a code: allow the sign-in only if it is %s. No "
        "password is typed here. The code works for %d minutes; waiting for the browser."
        % (offer.address_with_code or offer.address, offer.code, -(-offer.expires_in // 60)),
        file=sys.stderr,
        flush=True,
    )


#: The sessions to end with the program, by their ids, each with what ends it. They are held
#: for as long as they are open: a program may have let go of its client long before it ends,
#: and the client be gone with the memory it took.
_ended_with_program: dict[str, "Sessions"] = {}
#: The uploads that go on beside the clients' work.
_uploads: "weakref.WeakSet[RestUpload]" = weakref.WeakSet()


@atexit.register
def _end_at_exit() -> None:
    """The program is ending. First the sessions its clients opened: one try to end them, so
    that their machine does not run on, and never a wait of more than a few seconds for it.
    Then the keys that are still going up: where the program asked to see its progress, it
    stays for them, however long they take, and shows how far they are; Ctrl-C leaves at
    once. Elsewhere it doesn't stay. Either way what has arrived stays, and the next run
    carries on."""
    ended = []

    def end(held: "Sessions") -> None:
        try:
            held._end_what_was_opened()
            ended.append(held)
        except Exception as failed:  # noqa: BLE001 - a transport of the caller's own raises what it likes
            # A line for who logs, and no traceback under a program that did its work. Only the
            # kind of error: a transport of the caller's own may have put anything in its words.
            session_log.warning("the session was not ended with the program (%s): one left alone ends after a few idle minutes", type(failed).__name__)

    open_ = set(_ended_with_program.values())
    ending = [threading.Thread(target=end, args=(held,), daemon=True) for held in open_]
    sending = [upload for upload in list(_uploads) if not upload.done]
    try:
        started = []
        for thread in ending:
            try:
                thread.start()
                started.append(thread)
            except RuntimeError:
                # A Python that starts no more threads while it ends: the session is left, and
                # ends by itself after some idle minutes. Ending it here could keep the program
                # from ending for as long as the service or the caller's transport takes.
                session_log.warning("the session was not ended with the program: one left alone ends after a few idle minutes")
        until = time.monotonic() + 5
        for thread in started:
            thread.join(max(0.0, until - time.monotonic()))
        # (Looked at after the sessions: one may have finished meanwhile.)
        staying = [upload for upload in sending if upload._display.on and not upload.done]
        if staying and len(ended) == len(open_) and any(upload._ends_session for upload in staying):
            session_log.info(_native.still_sending())
        for upload in staying:
            with upload._display.staying():
                upload._thread.join()
        # (Looked at again: one may have finished while the others were waited for.)
        leaving = [upload for upload in sending if not upload._display.on and not upload.done]
        if leaving:
            session_log.info(_native.keys_cut_short())
        for upload in leaving:
            upload.stop(timeout=0)
    except KeyboardInterrupt:
        for upload in sending:
            upload.stop(timeout=0)


class Device:
    """This device: the secret key it keeps, and the keys the service holds for it.

    The secret key is made here, kept in the client's ``home`` folder (which only its owner
    can read) and never leaves it. The service gets evaluation keys, which let it compute
    on what this device encrypts and decrypt none of it. A device has a secret key for
    each kind of work (filling in forms, reading texts); models
    that do the same kind of work share it.
    """

    def __init__(
        self,
        models: dict[str, _native.Device],
        home: Optional[Path],
        on_set_up: Optional[Callable[[SetupProgress], None]] = None,
        ends_session: bool = True,
        display: Optional[Display] = None,
    ):
        self._models = models
        self._ends_session = ends_session
        self._display = display or Display()
        self.home = home
        #: The rest of the keys on its way, once ``set_up`` or ``send_rest`` started it.
        self.rest: Optional[RestUpload] = None
        self._set_up: list[str] = []
        self._on_set_up = on_set_up
        self._first_run_lock = threading.Lock()
        #: When a renewal was last started here, so that one the service does not take is
        #: not tried again after every request.
        self._renewal_tried: Optional[float] = None
        #: The models the service was found to have moved on, whose next key is to be made.
        self._moved_on: set[str] = set()
        #: The models whose unfinished second upload was looked for in this program.
        self._looked_for_rest: set[str] = set()

    def _told(self, on_progress: Optional[Callable[[SetupProgress], None]]):
        return self._display.heard_by(_tell(on_progress))

    def _first_run(self, model: str) -> None:
        """What a model's first request does on a device that was never set up for it: the
        set-up, for that model alone, with the client's ``on_set_up`` hearing its progress.
        Nothing when the device is set up. A key that was retired is renewed here, before
        a session is asked for, so that no machine is started with keys that are used for
        nothing more."""
        native = self._models[model]
        with self._first_run_lock:
            try:
                native.release()
                return
            except KeyRetiredError:
                native.renew(self._told(self._on_set_up), True)
                self._beside([native], self._on_set_up)
                return
            except NotSetUpError:
                pass
            if native.token() is None:
                raise NotSignedInError("not signed in: sign in before the first request")
            if not native.in_service():
                raise NotFoundError(f"the service does not have the model {model} in service")
            # The request's answer comes first; the rest of the keys is told of twice. Each
            # stage is logged by the library itself (``blindapi.setup``).
            self.set_up(self._on_set_up, models=[model], _watch_rest=False)

    def _mended(self, model: str, code: str) -> bool:
        """A session was refused with ``code``. Whether to ask for it once more: where the
        service no longer has this device's keys, or only ones for an earlier release, new ones
        are made and sent first. The library says what is to be done, and how often a device
        does it by itself."""
        # One at a time: a second thread that was refused finds the keys sent.
        with self._first_run_lock:
            todo = self._models[model].mend(code)
            if todo == "send_keys":
                self.set_up(self._on_set_up, models=[model], _watch_rest=False, _by_itself=True)
            return todo != "not"

    def _beside(
        self,
        natives: Sequence[_native.Device],
        tell: Optional[Callable[[SetupProgress], None]],
        renew: bool = False,
    ) -> None:
        """Start what goes up beside the device's work, if nothing is on its way already."""
        if self.rest is None or self.rest.done:
            told = self._display.heard_by(tell)
            self.rest = RestUpload(natives, None if told is None else _quietly(told), False, renew=renew, ends_session=self._ends_session, display=self._display)

    def _answered(self, model: str) -> None:
        """After every request that was answered: if the key it went under has been used for
        most of its budget, the next one is made and its keys sent while the device works
        (``device.rest``), so that no request has to wait for that when the key runs out.
        When that is, is the library's to say, from the device's own count."""
        if self.rest is not None and not self.rest.done:
            return
        if self._carry_on(model):
            return
        now = time.monotonic()
        if self._renewal_tried is not None and now - self._renewal_tried < 600:
            return
        native = self._models[model]
        try:
            due = native.renewal_due()
        except BlindAPIError:
            # The request was answered and its answer is not lost to a look at the key: what
            # is wrong in the folder is the next request's to say.
            return
        if due is not None or model in self._moved_on:
            self._moved_on.discard(model)
            self._renewal_tried = now
            self._beside([native], self._on_set_up, renew=True)

    def _carry_on(self, model: str) -> bool:
        """Once a program, after its first answer: a second upload that an earlier program
        began, or left undone, is taken up again, unless somebody put it off. Whether one
        was."""
        if model in self._looked_for_rest:
            return False
        self._looked_for_rest.add(model)
        native = self._models[model]
        try:
            waiting = native.rest_waiting()
        except BlindAPIError:
            # As for a look at the key: the answer is not lost to it.
            return False
        if waiting:
            self._beside([native], self._on_set_up)
        return waiting

    def _look_ahead(self, model: str) -> None:
        """At every new session: whether the service has moved the model on to a release this
        device's key is not for. The next one is then made after the request
        (``_answered``), while the service still takes the key in use."""
        try:
            if self._models[model].moved_on() is not None:
                self._moved_on.add(model)
        except BlindAPIError as error:
            # The session is there and works; what the service says of its next release is
            # for later, and is asked again at the next session.
            log.warning("%s", error)

    def renewal_due(self, model: Optional[str] = None) -> Optional[str]:
        """Why this device's key for ``model`` (the first model set up, if none is named)
        is due for renewal, in a sentence, or ``None`` while it is not. Asks the service
        nothing."""
        return self._models[self._of(model)].renewal_due()

    @shown
    def renew(
        self,
        on_progress: Optional[Callable[[SetupProgress], None]] = None,
        *,
        model: Optional[str] = None,
        at_once: bool = False,
    ) -> bool:
        """Renew this device's key for ``model`` now, if it is due, and wait for it. Whether
        the device is on a new key.

        Not needed: a key is used for a limited number of requests, and the client renews it
        by itself, in the background, well before they run out. This is for doing it at a
        time of your own. The key in use goes on working until the next one's keys are
        there. ``at_once`` does not wait for the service to have them prepared.
        """
        if self.rest is not None and not self.rest.done:
            self.rest.wait()
        native = self._models[self._of(model)]
        renewed = native.renew(self._told(on_progress), at_once)
        if renewed:
            self._beside([native], on_progress)
        return renewed

    def _of(self, model: Optional[str]) -> str:
        model = model or (self._set_up or [Scribe.model])[0]
        if model not in self._models:
            raise UnusableError(f"this version of the library knows no model called {model}")
        return model

    @shown
    def set_up(
        self,
        on_progress: Optional[Callable[[SetupProgress], None]] = None,
        *,
        models: Optional[Sequence[str]] = None,
        rest: Literal["background", "wait", "later"] = "background",
        _watch_rest: bool = True,
        _by_itself: bool = False,
    ) -> None:
        """Everything the device needs before its first request, and nothing if it is all there.

        It makes a secret key if the device has none, makes and sends the device's keys if
        the service does not hold them, and fetches and checks what each model needs on
        the device. Safe to call at every start: an upload that was cut short carries on
        with the parts still missing. ``on_progress`` hears of each stage.

        Calling this is not needed before a first request: a model's first request on a
        device that was never set up for it runs the set-up for that model by itself
        (the client's ``on_set_up`` hears its progress). It is here for setting a device up
        ahead of time, and for renewing a key that was retired.

        ``models`` names the models to set up (``["tacet"]``). Models that do the same kind
        of work share the device's keys, so a second one of a kind costs no new keys; one
        that does another kind of work has keys of its own, made and sent for it. Without
        ``models`` the ones this device was set up for before are looked after, and a device
        that has none yet raises ``UnusableError``: nothing is made or sent for a model
        nobody named.

        Where the service takes a device's keys in two uploads, this returns after the
        smaller first one: the device is ready, and the rest goes up on a thread of its
        own while it works (``device.rest``; ``on_progress`` hears of it from that thread
        as ``rest`` and ``whole``). ``rest="wait"`` returns only when the rest has arrived
        too, and ``rest="later"`` leaves it for ``send_rest``: it is put off, in every
        program that uses this folder, until that is called.
        """
        tell = self._told(on_progress)
        # Before anything is asked, made or kept: keys are for an account.
        if self._models[Scribe.model].token() is None:
            raise NotSignedInError("not signed in")
        for model in models or ():
            if model not in self._models:
                raise UnusableError(f"this version of the library knows no model called {model}")
        # Keys are large and each kind of work has its own, so none are made for a model
        # nobody named: without names, it is the models this device has that are looked after.
        wanted = models or [model for model, device in self._models.items() if _is_set_up(device)]
        if not wanted:
            raise UnusableError(
                "this device is not set up for any model yet: name the ones to set it up for, "
                'such as device.set_up(models=["tacet"])'
            )
        for model in wanted:
            self._models[model].set_up(tell, _by_itself)
        self._set_up = list(dict.fromkeys([*self._set_up, *wanted]))
        if rest == "later":
            for model in wanted:
                self._models[model].put_rest_off()
        else:
            watching = on_progress if _watch_rest or on_progress is None else _quietly(on_progress)
            upload = self.send_rest(watching, wait=False)
            if rest == "wait":
                upload.wait()

    @shown
    def send_rest(
        self,
        on_progress: Optional[Callable[[SetupProgress], None]] = None,
        *,
        again: bool = False,
        wait: bool = True,
    ) -> RestUpload:
        """Send the rest of the device's keys, where the service takes them in two uploads.

        ``set_up`` does this by itself; this is for a device set up with ``rest="later"``,
        for carrying on after a connection was lost, and with ``again=True`` for trying
        once more after it came out as ``refused``. It waits for the upload
        unless ``wait=False``. What has arrived is never sent again.
        """
        if self.rest is not None and not self.rest.done:
            if not wait:
                return self.rest
            self.rest.wait()
        models = self._set_up or list(self._models)
        natives = [self._models[model] for model in models]
        told = self._display.heard_by(on_progress)
        self.rest = RestUpload(natives, told, again, named=bool(self._set_up), ends_session=self._ends_session, display=self._display)
        if wait:
            self.rest.wait()
        return self.rest

    def keys(self, model: Optional[str] = None) -> Optional[KeysHeld]:
        """What the service holds of this device's keys for ``model`` (``"tacet"``), or
        ``None`` when it holds none. Models that do different kinds of work have keys of
        their own; without ``model`` this is the first model set up in this program."""
        models = [model] if model else self._set_up or [Scribe.model]
        held = self._models[models[0]].keys_held()
        return None if held is None else KeysHeld(*held)

    def __repr__(self) -> str:
        return f"Device(home={str(self.home)!r})" if self.home is not None else "Device(store)"


class Sessions:
    """This device's session: a machine that is ready for its requests.

    A model's namespace opens one (``client.scribe.session()``), and its requests do so
    by themselves; these are for looking at the open one and ending it when the work is
    done. Each device has one at a time for each kind of model, and an account as many
    as the service allows (``RefusedError`` with ``too_many_sessions`` past that). An
    open session keeps a machine running, so end it when you are done:
    ``client.sessions.end()``, or use the client in a ``with`` block, which ends it on
    the way out. One left alone ends after a few idle minutes.
    """

    def __init__(
        self,
        native: _native.Device,
        ended_with_program: bool = False,
        devices: Sequence[_native.Device] = (),
    ):
        self._native = native
        self._ended_with_program = ended_with_program
        #: This device for each kind of model: each asks after the session on its own keys.
        self._devices = list(devices) or [native]
        self.__opened: Optional[Session] = None
        #: The device whose request opened it: where a key change replaced the session on the
        #: way, that device knows which one stands for it now.
        self._opened_by: _native.Device = native

    @property
    def _opened(self) -> Optional[Session]:
        """The session a request of this client opened, until it is ended."""
        return self.__opened

    @_opened.setter
    def _opened(self, session: Optional[Session]) -> None:
        before, self.__opened = self.__opened, session
        if before is not None and _ended_with_program.get(before.id) is self:
            del _ended_with_program[before.id]
        if session is not None and self._ended_with_program:
            _ended_with_program[session.id] = self

    def _end_what_was_opened(self) -> None:
        """End the session this client opened, if it is still this device's open one. It is
        forgotten only once that is done, so that a try that failed can be made again."""
        opened = self._opened
        if opened is None:
            return
        current = self._opened_by.current_session()
        if current is not None and current.id == self._opened_by.session_now(opened):
            self._opened_by.end(current)
        self._opened = None

    def current(self) -> Optional[Session]:
        """This device's open session, if it has one. Starts nothing. Each kind of model
        has keys of its own, so this asks first for the one a request of this client
        opened, then for the others."""
        first = self._opened_by
        for device in [first, *(device for device in self._devices if device is not first)]:
            session = device.current_session()
            if session is not None:
                return session
        return None

    # (Whose a session is, and which one stands for it after a key change, the library says, from
    # the notes on the device's store: so any of the devices follows and ends any of its sessions.)

    def follow(self, session: Session) -> Session:
        """Wait once for news of a session of this device's: it answers when the session has
        changed, or after the service's longest wait with the session as it was. One that has
        ended is returned as over, with why. Another device's session is refused
        (``RefusedError``, ``keys_not_ours``); an answer about another session than the one
        asked after is a ``ProtocolError``, and no session. Where this device's key was
        renewed since, the session that took its place is returned."""
        return self._native.follow(session)

    def end(self, session: Optional[Session] = None) -> None:
        """End a session of this device's (its open one, if none is given). Another device's
        is refused (``RefusedError``, ``keys_not_ours``) and nothing is asked of the service;
        for one that is over already nothing is asked either."""
        given, session = session, session or self.current()
        if session is not None:
            self._native.end(session)
        # (Another one this client opened, for another kind of model, is still its to end.)
        if given is None or self._opened is None or self._opened.id == given.id:
            self._opened = None


def _credential(api_key: Optional[str], token: Optional[str]) -> Optional[str]:
    """What signs the calls: what was passed, then ``BLINDAPI_API_KEY``, then ``BLINDAPI_TOKEN``.
    One that was passed and can't be used is an error, never a reason to take another; its words
    hold nothing of it."""
    not_a_key = f"is not an API key: those are {_native.API_KEY_PREFIX} and 49 letters and digits"
    for name, given in (("api_key", api_key), ("token", token)):
        if given is not None and not given.strip():
            raise ValueError(f"{name} is empty")
        if given is not None and given != given.strip():
            raise ValueError(f"{name} has spaces around it")
    if api_key is not None and token is not None:
        raise ValueError("pass api_key or token, not both")
    if api_key is not None:
        chosen, named = api_key, "api_key"
    elif token is not None:
        chosen, named = token, "token"
    else:
        # A variable that is set and empty is a mistake (a secret that wasn't there), never a
        # reason to take another credential.
        for name in ("BLINDAPI_API_KEY", "BLINDAPI_TOKEN"):
            if name in os.environ and not os.environ[name].strip():
                raise ValueError(f"{name} is set but empty")
        named = "BLINDAPI_API_KEY" if "BLINDAPI_API_KEY" in os.environ else "BLINDAPI_TOKEN"
        chosen = os.environ.get(named)
        if chosen is None:
            return None
    if chosen != chosen.strip():
        raise ValueError(f"{named} has spaces around it")
    # What is meant as a key, by its beginning, has a key's whole form, wherever it was given.
    if (named in ("api_key", "BLINDAPI_API_KEY") or chosen.startswith(_native.API_KEY_PREFIX)) and not _native.well_formed_api_key(chosen):
        raise ValueError(f"{named} {not_a_key}")
    return chosen


class BlindAPI:
    """A BlindAPI account, on this device.

    ``base_url`` is the service's address and ``api_key`` signs the account's calls: a key made
    in the app, for a program that runs by itself. ``token`` is a device's sign-in, from
    ``sign_in``, and does the same; give one of the two, and keep either as you would a
    password. Without them the client reads ``BLINDAPI_BASE_URL``, then ``BLINDAPI_API_KEY``
    or else ``BLINDAPI_TOKEN``, and else the sign-in kept in ``home``: what the program passes
    comes first, then the API key, then the token. ``home`` is the folder this device keeps
    its secret key in: ``$BLINDAPI_HOME``, or ``~/.blindapi``.

    Use it in a ``with`` block (``with BlindAPI(...) as client:``): a request opens a
    session, which keeps a machine running, and leaving the block ends it. Outside one,
    ``client.close()`` or ``client.sessions.end()`` does, and a session this client opened
    is also ended when the program exits unless ``end_session_at_exit`` is false.

    Then a namespace a model, such as ``client.tacet``. Nothing has to be set up by hand:
    the first request to a model sets this device up for it (its keys are made here
    and sent), and ``on_set_up`` hears of each stage of that, as ``device.set_up``'s
    ``on_progress`` does (``on_set_up=lambda progress: print(progress.describe())``).
    ``on_session`` hears of every change of a session a request opens for itself, such as
    waiting for a machine (``on_session=lambda session: print(session.describe())``).
    The client also logs through Python's ``logging``, whatever callbacks it was given,
    and shows nothing until a program turns that on: ``logging.basicConfig(level=logging.INFO)``
    shows the stages of a set-up (``blindapi.setup``) and of a session
    (``blindapi.session``) and that a request is on its way and answered
    (``blindapi.request``), ``logging.DEBUG`` every request with its status, sizes and
    time (``blindapi.http``), and ``logging.getLogger("blindapi").setLevel(...)`` sets the
    level for this library alone. No level logs the secret key, the token, the text sent
    or anything that comes back of it. What the package
    writes by itself is a sign-in's address and code, when ``sign_in`` was given nothing to
    show them with, and the progress below where it was asked for: on standard error, and in no
    log.

    Some jobs are offered as two models, the fast one beside the accurate one:
    ``client.tacet.fast``, ``client.heron.fast`` and ``client.cascade.fast`` have the calls
    of the namespace they are in. A session is with one model, so end the open one
    (``client.sessions.end()``) before turning to the other.

    With ``progress=True``, or ``BLINDAPI_PROGRESS=1`` where standard error is a terminal, a
    call that takes a while shows how far it is on standard error, and takes that off the screen before it
    returns. Without either nothing is shown; ``progress=False`` keeps it off whatever the
    variable says.

    ``keys_at_once`` sends the device's keys in one upload even where the service takes
    them in two (a smaller first one, after which the device is ready).
    """

    def __init__(
        self,
        base_url: Optional[str] = None,
        *,
        api_key: Optional[str] = None,
        token: Optional[str] = None,
        home: Union[str, os.PathLike, _Home] = DEFAULT_HOME,
        store: Optional[Store] = None,
        transport: Optional[Transport] = None,
        keys_at_once: bool = False,
        on_set_up: Optional[Callable[[SetupProgress], None]] = None,
        on_session: Optional[Callable[[Session], None]] = None,
        end_session_at_exit: bool = True,
        progress: Optional[bool] = None,
    ):
        self._display = Display(progress)
        store_key = None
        if home is None and store is None:
            # (Said as nothing, say an unset variable: the folder it stands for, never the
            # program's working directory.)
            home = DEFAULT_HOME
        if store is not None:
            if not isinstance(home, _Home) and home is not None:
                raise ValueError("pass home or store, not both")
            store_key = os.environ.get("BLINDAPI_STORE_KEY")
            if not store_key:
                raise ValueError(
                    "a store needs BLINDAPI_STORE_KEY, the key everything in it is sealed with: 32 random "
                    "bytes in hexadecimal (python3 -c \"import secrets; print(secrets.token_hex(32))\")"
                )
            home = None
        elif isinstance(home, _Home):
            home = os.environ.get("BLINDAPI_HOME") or Path.home() / ".blindapi"
        home = Path(home).expanduser() if home is not None else None
        base_url = base_url or os.environ.get("BLINDAPI_BASE_URL")
        token = _credential(api_key, token)
        # The sign-in this folder keeps (``client.sign_in()``, or the ``blindapi`` command's
        # ``sign-in``) is used where no token was given, for the service it was made with. A
        # token or key given here never goes to that service unless it is named.
        kept = _native.kept_account(home) if home is not None else None
        if token is None and kept is not None and (base_url is None or base_url.rstrip("/") == kept[0].rstrip("/")):
            base_url, token = base_url or kept[0], kept[1]
        if not base_url:
            raise ValueError(
                "no service address: pass base_url or set BLINDAPI_BASE_URL, or sign this "
                "folder in first (blindapi sign-in --backend URL)"
            )
        self.base_url = base_url.rstrip("/")
        # A device a model, all on the one folder: the secret key and the keys the service
        # holds are shared, and what a model needs on the device is kept by its name.
        self._models = {
            model: _native.Device(
                self.base_url, home or Path(), model, transport, keys_at_once, self._display.native, store, store_key
            )
            for model in _MODELS
        }
        # What is the account's and no model's goes through any of them.
        self._native = self._models[Scribe.model]
        if token:
            self._sign(token)
        self.device = Device(self._models, home, on_set_up, end_session_at_exit, self._display)
        self.sessions = Sessions(self._native, end_session_at_exit, list(self._models.values()))

        def opened(session: Session, model: str) -> None:
            before, self.sessions._opened = self.sessions._opened, session
            self.sessions._opened_by = self._models[model]
            if before is not None and before.id == session.id:
                return
            # Said once a session, beside the library's own "ready": an open session
            # keeps a machine running.
            if session.how_to_end:
                session_log.info(session.how_to_end)
            self.device._look_ahead(model)

        def namespace(kind, model=None):
            made = kind(
                self._models[model or kind.model],
                self.device._first_run,
                on_session,
                opened,
                self.device._answered,
                model=model,
                mended=self.device._mended,
                display=self._display,
            )
            if model is None and f"{kind.model}-fast" in self._models:
                made.fast = namespace(kind, f"{kind.model}-fast")
            return made

        self.scribe: Scribe = namespace(Scribe)
        self.tacet: Tacet = namespace(Tacet)
        self.heron: Heron = namespace(Heron)
        self.cascade: Cascade = namespace(Cascade)
        self.amber: Amber = namespace(Amber)

    # Done with it.

    def close(self) -> None:
        """End the session a request of this client opened, if it is still open. An open
        session keeps a machine running until it has been idle for some minutes; this ends
        it now. The device stays set up and the account signed in: the client can be used
        again, and its next request opens a new session. A client that has signed out has
        nothing left to end: ``sign_out`` ended its session first."""
        if not self.signed_in:
            return
        self.sessions._end_what_was_opened()

    def __enter__(self) -> "BlindAPI":
        return self

    def __exit__(self, kind, error, trace) -> None:
        if error is None:
            self.close()
            return
        try:
            self.close()
        except Exception:  # noqa: BLE001 - what went wrong inside the block is what its caller hears
            log.debug("the session could not be ended on the way out of a block that failed")

    # The account.

    def _sign(self, token: str) -> None:
        for device in self._models.values():
            device.sign(token)

    @property
    def token(self) -> Optional[str]:
        """The token that signs this client's calls, for keeping it between runs."""
        return self._native.token()

    @property
    def signed_in(self) -> bool:
        return self.token is not None

    def sign_in(
        self,
        on_offer: Optional[Callable[[SignInOffer], None]] = None,
        *,
        name: Optional[str] = None,
        keep: bool = True,
    ) -> SignedIn:
        """Sign this device in, from a browser. No password is typed or seen here.

        The service gives an address and a short code. ``on_offer`` is called with them
        (``offer.address_with_code`` or ``offer.address`` is the page to open, on this
        computer or any other; ``offer.code`` is the code the page shows too, to check
        before allowing); without it they are written on standard error, as a prompt and
        never as a log record, so that they are always seen.
        Then this waits while you sign in on that page and allow the sign-in there, for as
        long as the code works (``offer.expires_in`` seconds).

        ``name`` is what the page calls this device (this computer's name, unless said).
        With ``keep`` (the default) the sign-in is kept in the client's ``home`` folder,
        which only its owner can read, so that the next ``BlindAPI()`` and the
        ``blindapi`` command find the device signed in, and the sign-in the folder had before
        is ended: this device's keys go with the one sign-in. A client with a store of its own
        keeps none (give it ``api_key`` or ``token``). Returns ``SignedIn``: the account
        and until when, as the service states them. A sign-in nobody allowed in time, or
        that was refused on the page, raises ``RefusedError`` (``sign_in_expired``,
        ``sign_in_refused``).
        """
        with self._display.during():
            offer = self.begin_sign_in(name=name)
            if on_offer is not None:
                self._display.native.settle()
                on_offer(offer)
            elif not self._display.shows_offers:
                self._display.native.settle()
                _show_offer(offer)
            # (The display shows the address and the code itself.)
            return self.finish_sign_in(offer, keep=keep)

    def begin_sign_in(self, *, name: Optional[str] = None) -> SignInOffer:
        """The first half of ``sign_in``, for a program that shows the address and the
        code its own way: what to show. Nothing is signed in until ``finish_sign_in``."""
        return self._native.begin_sign_in(name or socket.gethostname() or "a Python program")

    @shown
    def finish_sign_in(
        self,
        offer: SignInOffer,
        on_wait: Optional[Callable[[int], None]] = None,
        *,
        keep: bool = True,
    ) -> SignedIn:
        """The second half: wait until the sign-in was allowed in a browser. ``on_wait``
        hears, every few seconds, how many seconds the code still works for."""
        account, expires_at = self._native.finish_sign_in(offer, on_wait)
        self._sign(self._native.token())
        # A client with a store of its own keeps no sign-in: it is given an API key or a token.
        note = self._native.keep_account() if keep and self.device.home is not None else None
        return SignedIn(account, expires_at, note)

    def sign_out(self) -> None:
        """End this sign-in on the service's side and forget it in the ``home`` folder.
        The secret key stays on the device. A client signed with an API key only stops using
        it: the key stays valid for other programs, and is revoked in the app. The session this
        client opened is ended first, while the client can still end it; where that fails, the
        sign-out goes on all the same and the failure is raised after it."""
        signed_by_device = not (self.token or "").startswith(_native.API_KEY_PREFIX)
        steps = [self.sessions._end_what_was_opened]
        if signed_by_device:
            steps += [self._native.sign_out, self._native.forget_account]
        steps += [device.unsign for device in self._models.values()]
        # Each step is taken whatever the ones before raised, Ctrl-C included, and the first
        # failure is raised at the end: the client is unsigned in any case. An interrupt is
        # raised in preference to an error, so that the program still stops.
        first: Optional[BaseException] = None
        for step in steps:
            try:
                step()
            except BaseException as failed:  # noqa: BLE001 - the steps after it are still to be taken
                if first is None or (isinstance(first, Exception) and not isinstance(failed, Exception)):
                    first = failed
        if first is not None:
            raise first

    def usage(self) -> Usage:
        """What the account's pages have used: counts, sizes and seconds of computing."""
        return Usage._from_json(self._native.usage())

    def __repr__(self) -> str:
        signed = "signed in" if self.signed_in else "not signed in"
        return f"BlindAPI({self.base_url!r}, {signed})"
