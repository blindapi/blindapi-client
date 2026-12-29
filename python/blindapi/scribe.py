"""Scribe: fills in the forms of a web page with values from a vault on this device.

A task is one thing the user asked for ("Sign in to my Acme account."). It runs as a loop
of steps on a page: the page is read and encrypted here, the service computes on it without
seeing it, the reply is opened here, and what it proposes is checked on this device before
any of it reaches the caller. ``ScribeTask.run`` is that loop on a browser; ``step`` is one
turn of it for a caller that drives the browser itself.
"""

from __future__ import annotations

import asyncio
import contextlib
import json
from dataclasses import dataclass, field
from typing import Any, Callable, ContextManager, Iterator, Mapping, Optional, Protocol, Sequence, TypeVar, Union

from blindapi import _native
from blindapi._display import shown
from blindapi._model import Model
from blindapi._native import Session
from blindapi.errors import RefusedError, UnusableError
from blindapi.types import Vault

PROBE: str = _native.probe()
"""The function a browser runs on one element of the page (``(element) => {...}``, as
JavaScript source) to say what the device needs to know of it before acting on it. Its
result, as JSON text, is what ``look`` returns."""

Look = Callable[[str, str], Optional[str]]
"""Looks at one control of the page: given the browser's reference for it and the probe (a
function of one element, as JavaScript source), runs the probe on that element and returns
the result as JSON text, or ``None`` if it could not: a ``Looked``, which also says where the
control is. ``Browser.probe`` is one."""


class Looked(str):
    """What the probe said of a control, as JSON text, and where that control is: ``frames`` are
    the addresses of the document it is in, then of the frame around that one, and so on up to the
    page's own, which is the last.

    They have to come from the browser's driver, of the very element the probe ran on, and never
    from the page or from anything the probe gave: the probe runs in the page, and a page can
    answer in its place. A frame that the browser holds apart from the one around it whatever its
    address says (one in a sandbox) is ``null``. Without ``frames`` (a plain ``str`` has none) no
    login and no card is used on the control.
    """

    frames: Optional[tuple[str, ...]]

    def __new__(cls, said: str, frames: Optional[Sequence[str]] = None) -> Looked:
        looked = super().__new__(cls, said)
        looked.frames = None if frames is None else tuple(frames)
        return looked


MayLeave = Callable[[str, Optional[str], Optional[bytes]], bool]
"""Whether a request that takes the page or a frame of it somewhere may go: given its address,
its ``Content-Type`` and what it sends. What ``Browser.guard`` asks."""


class BrowserError(Exception):
    """The browser could not carry out a call, or the page could not be read. What went wrong is
    one of a few sentences of the library's. The browser driver's own words are in none of it,
    not as its cause either: they may repeat what was typed. A failed call is told to the model at
    the next step, and the task goes on."""


class NotGuardedError(Exception):
    """The hold on the browser's requests (``ScribeTask.guard``) could not be put on, and the
    task is stopped before anything more is typed. It is no ``BrowserError``, which a loop of
    your own goes on after."""


T = TypeVar("T")


def quietly(work: Callable[[], T], kind: type[Exception] = BrowserError) -> T:
    """What ``work`` gives, which is the browser driver's; where that fails, our own error in
    the library's words. It is raised once the driver's is let go, so that it has none of it."""
    try:
        return work()
    except NotGuardedError as error:
        failed, said = NotGuardedError, _native.trouble(str(error))
    except BrowserError as error:
        failed, said = kind, _native.trouble(str(error))
    except Exception as error:  # noqa: BLE001 - whatever a driver raises, it may have the values in it
        failed, said = kind, _native.trouble(f"{type(error).__name__}: {error}")
    raise failed(said)


class _Quiet:
    """A browser whose errors are ours."""

    def __init__(self, browser: Browser):
        self._browser = browser

    def snapshot(self) -> str:
        return quietly(self._browser.snapshot)

    def probe(self, target: str, script: str) -> Optional[str]:
        return quietly(lambda: self._browser.probe(target, script))

    def call(self, tool: str, arguments: Mapping[str, Any]) -> None:
        return quietly(lambda: self._browser.call(tool, arguments))


#: What a run says when it cannot read the page it is to begin with.
UNREADABLE = "The browser page is closed or can't be read. Open a page and run again. No machine was started."


class Browser(Protocol):
    """What a task needs of a browser. ``blindapi.playwright`` has one for a Playwright
    page; any other driver is these three methods."""

    def snapshot(self) -> str:
        """The page as text: its address and its accessibility tree with a reference on
        every element (the text of Playwright MCP's ``browser_snapshot``)."""
        ...

    def probe(self, target: str, script: str) -> Optional[str]:
        """Run ``script`` on the element ``target`` refers to and return its result as
        JSON text, or ``None`` if the element cannot be reached. The result is a ``Looked``,
        with the frames the element is in as the browser's driver knows them. Without those no
        login and no card is typed."""
        ...

    def call(self, tool: str, arguments: Mapping[str, Any]) -> None:
        """Carry out one call (a tool of Playwright MCP by name, with its arguments), on the
        very element that was probed for this target, wherever the page has gone since.
        A text is written into that element, never typed to wherever the focus is.
        Raises ``BrowserError`` when the browser could not."""
        ...

    # A browser that can stop a request before it leaves has a fourth, ``guard(may_leave)``: a
    # context manager, inside which every navigation of the page (its frames and the windows it
    # opens too) is asked about with ``may_leave`` (``MayLeave``) and stopped if it says no.


@dataclass(frozen=True)
class Call:
    """One call to make in the browser. It has passed the device's checks; its arguments
    hold the vault's own values, so they are in no ``repr``."""

    action: str
    tool: str
    arguments: Mapping[str, Any] = field(repr=False)
    #: Whether it is a press that sends a form. Just before making it, ask
    #: ``ScribeTask.press_refused``: the page may have changed since the step.
    look_again: bool = False


@dataclass(frozen=True)
class HeldBack:
    """Something the model proposed and the device's checks refused, with the reason. It
    is for the user's eyes: nothing of it is sent anywhere."""

    action: str
    why: str


@dataclass(frozen=True)
class Act:
    """Make these calls in the browser, in order, then step again on the new page."""

    calls: tuple[Call, ...]
    held_back: tuple[HeldBack, ...] = ()


@dataclass(frozen=True)
class Stop:
    """The task is over, and nothing more is sent for it.

    ``reason`` is ``done`` (the model says the task is complete), ``gave_up`` (it says it
    cannot do the task), ``not_sent`` (the form was not to be sent, by ``submit=False`` or by
    the task: it is filled as far as Scribe could, and no button was pressed),
    ``stuck`` (nothing can be carried out that would change the page; ``held_back`` says
    what was refused), ``step_limit`` (the task has sent as many pages as it may) or
    ``dropped`` (the reply could not be used). After ``dropped`` do not run the task again
    by itself: tell the user it did not work. In a loop of your own, ``held_back`` here has
    the last step's refusals; the ones before it came with each ``Act``.
    """

    reason: str
    held_back: tuple[HeldBack, ...] = ()

    @property
    def done(self) -> bool:
        return self.reason == "done"


Step = Union[Act, Stop]


@dataclass(frozen=True)
class Said:
    """What the model proposed at the last step, before the device's checks."""

    labels: tuple[str, ...]
    actions: tuple[str, ...]


@dataclass(frozen=True)
class ScribeResult:
    """How a task on a browser ended."""

    stop: Stop
    #: Pages sent to the service.
    pages: int
    #: Calls made in the browser.
    calls: int
    #: Everything the device's checks held back along the way.
    held_back: tuple[HeldBack, ...]
    #: What the browser could not carry out, one line a failed call, in the library's words.
    browser_errors: tuple[str, ...]
    #: What the task stopped on its way, a sentence each: a form or a link that would have taken
    #: what was typed to where it may not go.
    notes: tuple[str, ...] = ()
    #: What lay over what was to be pressed, where something did: a reason why the task stopped,
    #: as a sentence for the person.
    in_the_way: Optional[str] = None

    @property
    def done(self) -> bool:
        return self.stop.done


def _held_back(given: Sequence[Mapping[str, str]]) -> tuple[HeldBack, ...]:
    return tuple(HeldBack(item["action"], item["why"]) for item in given)


def _step(text: str) -> Step:
    given = json.loads(text)
    if "stop" in given:
        return Stop(given["stop"], _held_back(given.get("refused", ())))
    calls = tuple(
        Call(call["action"], call["tool"], call["arguments"], bool(call.get("look_again")))
        for call in given["calls"]
    )
    return Act(calls, _held_back(given["refused"]))


class _Tally:
    """What a run on a browser adds up to."""

    def __init__(self) -> None:
        self.calls = 0
        self.held_back: list[HeldBack] = []
        self.browser_errors: list[str] = []

    def result(self, stop: Stop, native: _native.Task) -> ScribeResult:
        held_back = tuple(dict.fromkeys([*self.held_back, *stop.held_back]))
        return ScribeResult(
            stop, native.sent(), self.calls, held_back, tuple(self.browser_errors), tuple(native.notes()), native.in_the_way()
        )


class ScribeTask:
    """One thing the user asked for, as a loop of steps on a page."""

    def __init__(
        self, scribe: Scribe, native: _native.Task, session: Optional[Session]
    ):
        self._scribe = scribe
        self._device = scribe._device
        self._native = native
        self._session = session
        #: Whether the task asks for its sessions itself: one it was given is its caller's.
        self._own = session is None
        #: Whether a step was called off on its way (Ctrl-C, a cancelled call of asyncio's): its
        #: page may have been sent, and what came of it is not known.
        self._called_off = False
        self._display = scribe._display

    @property
    def session(self) -> Session:
        """The session the task's pages go to: this device's open one, waited for if it
        is not ready yet."""
        if self._session is None:
            self._session = self._scribe.session()
        return self._session

    def step(
        self,
        snapshot: str,
        look: Optional[Look] = None,
        *,
        facts: Optional[Mapping[str, str]] = None,
    ) -> Step:
        """One step on a page.

        ``snapshot`` is the page as text (see ``Browser.snapshot``). ``look`` looks at a
        control of the live page (see ``Look``); it is called for every control once the
        reply has come, just before acting. ``facts`` is the same taken earlier, by the
        control's short id, for a saved snapshot. A control nobody looked at is refused, and one that
        nobody says the frames of (``Looked``) gets no login and no card.

        Returns ``Act`` (make its calls in the browser, asking ``press_refused`` before each
        with ``look_again``, tell ``browser_errors`` what failed, take a new snapshot and step
        again) or ``Stop``. A network or server failure raises and leaves the task as it was; a
        step stopped with Ctrl-C ends the task. Where the session is over by then and the task had
        asked for it itself, it asks for another one and makes the step once more, once.
        """
        return self._stepped(snapshot, look, facts, None)

    @shown
    def _stepped(
        self, snapshot: str, look: Optional[Look], facts: Optional[Mapping[str, str]], stop: Optional[Callable[[], bool]]
    ) -> Step:
        if self._called_off:
            raise UnusableError("this task was called off in the middle of a step, and is over: make a new one")
        session = self.session
        try:
            return self._step(session, snapshot, look, facts, stop)
        except RefusedError as refused:
            if refused.code != "session_not_ready" or not self._own:
                raise
        self._session = None
        return self._step(self.session, snapshot, look, facts, stop)

    def _step(
        self,
        session: Session,
        snapshot: str,
        look: Optional[Look],
        facts: Optional[Mapping[str, str]],
        stop: Optional[Callable[[], bool]],
    ) -> Step:
        try:
            text = self._sent(session, snapshot, look, facts, stop)
        except (KeyboardInterrupt, asyncio.CancelledError):
            self._called_off = True
            raise
        self._scribe._answered()
        return _step(text)

    def _sent(
        self,
        session: Session,
        snapshot: str,
        look: Optional[Look],
        facts: Optional[Mapping[str, str]],
        stop: Optional[Callable[[], bool]],
    ) -> str:
        if look is not None:
            watch = lambda target, _id: look(target, PROBE)  # noqa: E731
            return self._device.step(session, self._native, snapshot, look=watch, stop=stop)
        return self._device.step(session, self._native, snapshot, facts=dict(facts or {}), stop=stop)

    def press_refused(self, call: Call, look: Look) -> Optional[HeldBack]:
        """For a call with ``look_again``, just before it is made: looks at its control once
        more (``look`` as for ``step``) and returns ``None`` if the press may be made, or
        what was held back and why; then do not make it. ``run`` does this by itself.
        """
        return self._pressed(call, look(call.arguments["target"], PROBE))

    def _pressed(self, call: Call, looked: Optional[str]) -> Optional[HeldBack]:
        why = self._native.press_refused(call.action, looked)
        return None if why is None else HeldBack(call.action, why)

    def guard(self, browser: Browser) -> ContextManager[None]:
        """A second hold on where a value goes, for the time of a ``with`` block: a navigation
        or a form the page sends is stopped before it leaves if it carries something this task
        typed to where it may not go. For a browser that can (``Browser.guard``; the Playwright
        one does); any other is as it was. Where the hold cannot be put on, or not again before a
        call, that raises ``NotGuardedError``. ``run`` does this by itself.

        It sees where a page sends a request first, not where the answer sends it on to, nor what
        a service worker of the site answers or sends (``service_workers="block"`` for the
        Playwright context turns those off).
        """
        guard = getattr(browser, "guard", None)
        return guard(self._native.leaving().may_leave) if guard else contextlib.nullcontext()

    def browser_errors(self, errors: Sequence[str]) -> list[str]:
        """What the browser said went wrong with the calls of the step just made, one text
        a failed call, as the browser said it. The model reads them at the next step.

        Gives back what the model is told of each, which is what to show: what kind of trouble it
        was, in one of the library's sentences. The browser's own words may have what was typed in
        them, and are kept nowhere."""
        return self._native.browser_errors(list(errors))

    @shown
    def run(self, browser: Browser) -> ScribeResult:
        """Run the task on a browser until it stops. A page that is closed, or cannot be
        read, raises ``BrowserError`` before a session is asked for."""
        # Read first: a session may start a machine, which takes minutes, and this page is
        # what it would be for.
        try:
            snapshot: Optional[str] = browser.snapshot()
        except Exception:  # noqa: BLE001 - see `quietly`
            snapshot = None
        if snapshot is None:
            raise BrowserError(UNREADABLE)
        with self._guarded(browser):
            return self._run(_Quiet(browser), snapshot, _Tally())

    @contextlib.contextmanager
    def _guarded(self, browser: Browser) -> Iterator[None]:
        guard = quietly(lambda: self.guard(browser), NotGuardedError)
        quietly(guard.__enter__, NotGuardedError)
        try:
            yield
        finally:
            quietly(lambda: guard.__exit__(None, None, None))

    def _run(self, browser: Browser, snapshot: str, tally: _Tally) -> ScribeResult:
        while True:
            step = self.step(snapshot, browser.probe)
            if isinstance(step, Stop):
                return tally.result(step, self._native)
            tally.held_back.extend(step.held_back)
            errors = []
            for call in step.calls:
                if call.look_again:
                    refused = self.press_refused(call, browser.probe)
                    if refused is not None:
                        tally.held_back.append(refused)
                        continue
                try:
                    browser.call(call.tool, call.arguments)
                    tally.calls += 1
                except BrowserError as error:
                    # The model reads what went wrong and tries again.
                    errors.append(f"{call.action}: {error}")
            tally.browser_errors.extend(self.browser_errors(errors))
            snapshot = browser.snapshot()

    @property
    def stopped(self) -> Optional[Stop]:
        """Why the task has stopped, or ``None`` while it runs."""
        text = self._native.stopped()
        stop = _step(text) if text else None
        return stop if isinstance(stop, Stop) else None

    @property
    def pages_sent(self) -> int:
        return self._native.sent()

    @property
    def allowed(self) -> tuple[str, ...]:
        """The kinds of vault value the task may use: read off its wording, plus ``allow``.
        ``card`` is among them only where ``allow`` named it."""
        return tuple(self._native.allowed())

    @property
    def said(self) -> Optional[Said]:
        said = self._native.said()
        return Said(tuple(said[0]), tuple(said[1])) if said else None

    def __repr__(self) -> str:
        stopped = self.stopped
        state = stopped.reason if stopped else "running"
        return f"ScribeTask({state}, {self.pages_sent} pages sent)"


class Scribe(Model):
    """``client.scribe``: a browser agent that fills in the forms of a page."""

    model = "scribe"

    def task(
        self,
        text: str,
        vault: Optional[Vault] = None,
        *,
        allow: Sequence[str] = (),
        whole_page: bool = False,
        max_steps: Optional[int] = None,
        submit: bool = True,
        session: Optional[Session] = None,
    ) -> ScribeTask:
        """A task in the user's words, with the vault it may type from.

        What the task may use is read off its wording, in English: "Sign in to my Acme
        account." may use the login saved for the page's site and nothing else. ``allow``
        names kinds of value it may use as well (``login``, ``card``, ``address``,
        ``name``, ``email``, ``phone``, ``birth``); a wording that is not understood
        allows nothing until ``allow`` says what. No wording gives leave to use a payment
        card: that takes ``allow=["card"]``. A kind the task rules out ("don't use my phone
        number") is not used, whatever ``allow`` names. 

        With ``submit=False`` no button is pressed, whatever the task says: the form is
        filled, and the run ends with ``not_sent``. That is the sure way to say it. "Don't
        submit it" in the task is read too, but not every wording is understood.

        ``whole_page`` gives the model the whole page instead of the form cut out of it.
        ``max_steps`` is the most pages the task sends (8 unless said). ``session`` is the
        session to use; without it this device's open one is, and is waited for.
        """
        vault = vault or Vault({})
        native = _native.Task(
            text, vault._values, vault._sites, list(allow), whole_page, max_steps, submit
        )
        return ScribeTask(self, native, session)

    def run(
        self,
        browser: Browser,
        text: str,
        vault: Optional[Vault] = None,
        *,
        allow: Sequence[str] = (),
        whole_page: bool = False,
        max_steps: Optional[int] = None,
        submit: bool = True,
        session: Optional[Session] = None,
    ) -> ScribeResult:
        """Run a task on a browser until it stops: ``task(...).run(browser)``."""
        task = self.task(
            text,
            vault,
            allow=allow,
            whole_page=whole_page,
            max_steps=max_steps,
            submit=submit,
            session=session,
        )
        return task.run(browser)
