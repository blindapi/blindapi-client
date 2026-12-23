"""Scribe: fills in the forms of a web page with values from a vault on this device.

A task is one thing the user asked for ("Sign in to my Acme account."). It runs as a loop
of steps on a page: the page is read and encrypted here, the service computes on it without
seeing it, the reply is opened here, and what it proposes is checked on this device before
any of it reaches the caller. ``ScribeTask.run`` is that loop on a browser; ``step`` is one
turn of it for a caller that drives the browser itself.
"""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from typing import Any, Callable, Mapping, Optional, Protocol, Sequence, Union

from blindapi import _native
from blindapi._model import Model
from blindapi._native import Session
from blindapi.types import Vault

PROBE: str = _native.probe()
"""The function a browser runs on one element of the page (``(element) => {...}``, as
JavaScript source) to say what the device needs to know of it before acting on it. Its
result, as JSON text, is what ``look`` returns."""

Look = Callable[[str, str], Optional[str]]
"""Looks at one control of the page: given the browser's reference for it and the probe (a
function of one element, as JavaScript source), runs the probe on that element and returns
the result as JSON text, or ``None`` if it could not. ``Browser.probe`` is one."""


class BrowserError(Exception):
    """The browser could not carry out a call. Its first line is told to the model at the
    next step, and the task goes on."""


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
        JSON text, or ``None`` if the element cannot be reached."""
        ...

    def call(self, tool: str, arguments: Mapping[str, Any]) -> None:
        """Carry out one call (a tool of Playwright MCP by name, with its arguments).
        Raises ``BrowserError`` when the browser could not."""
        ...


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

    ``reason`` is ``done`` (the task is complete), ``gave_up`` (the model cannot do it),
    ``stuck`` (nothing can be carried out that would change the page; ``held_back`` says
    what was refused), ``step_limit`` (the task has sent as many pages as it may) or
    ``dropped`` (the reply could not be used). After ``dropped`` do not run the task again
    by itself: tell the user it did not work.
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
    #: What the browser could not carry out, one line a failed call.
    browser_errors: tuple[str, ...]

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
        Call(call["action"], call["tool"], call["arguments"], bool(call.get("look_again"))) for call in given["calls"]
    )
    return Act(calls, _held_back(given["refused"]))


def _first_line(error: BaseException) -> str:
    lines = [line.strip() for line in str(error).splitlines() if line.strip()]
    return (lines[0] if lines else type(error).__name__)[:160]


class _Tally:
    """What a run on a browser adds up to."""

    def __init__(self) -> None:
        self.calls = 0
        self.held_back: list[HeldBack] = []
        self.browser_errors: list[str] = []

    def result(self, stop: Stop, pages: int) -> ScribeResult:
        held_back = tuple(dict.fromkeys([*self.held_back, *stop.held_back]))
        return ScribeResult(
            stop, pages, self.calls, held_back, tuple(self.browser_errors)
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

    @property
    def session(self) -> Session:
        """The session the task's pages go to: the account's open one, waited for if it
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
        control's short id, for a saved snapshot. A control nobody looked at is refused.

        Returns ``Act`` (make its calls in the browser, asking ``press_refused`` before each
        with ``look_again``, tell ``browser_errors`` what failed,
        take a new snapshot and step again) or ``Stop``. A network or server failure raises
        and leaves the task as it was.
        """
        session = self.session
        if look is not None:
            watch = lambda target, _id: look(target, PROBE)  # noqa: E731
            text = self._device.step(session, self._native, snapshot, look=watch)
        else:
            text = self._device.step(
                session, self._native, snapshot, facts=dict(facts or {})
            )
        self._scribe._answered()
        return _step(text)

    def press_refused(self, call: Call, look: Look) -> Optional[HeldBack]:
        """For a call with ``look_again``, just before it is made: looks at its control once
        more (``look`` as for ``step``) and returns ``None`` if the press may be made, or
        what was held back and why; then do not make it. ``run`` does this by itself.
        """
        return self._pressed(call, look(call.arguments["target"], PROBE))

    def _pressed(self, call: Call, looked: Optional[str]) -> Optional[HeldBack]:
        why = self._native.press_refused(call.action, looked)
        return None if why is None else HeldBack(call.action, why)

    def browser_errors(self, errors: Sequence[str]) -> None:
        """What the browser said went wrong with the calls of the step just made, one text
        a failed call. The model reads them at the next step."""
        self._native.browser_errors(list(errors))

    def run(self, browser: Browser) -> ScribeResult:
        """Run the task on a browser until it stops. A page that is closed, or cannot be
        read, raises ``BrowserError`` before a session is asked for."""
        # Read first: a session may start a machine, which takes minutes, and this page is
        # what it would be for.
        try:
            snapshot = browser.snapshot()
        except Exception as error:
            raise BrowserError(UNREADABLE) from error
        self._session = self.session
        tally = _Tally()
        while True:
            step = self.step(snapshot, browser.probe)
            if isinstance(step, Stop):
                return tally.result(step, self.pages_sent)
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
                    errors.append(f"{call.action}: {_first_line(error)}")
            tally.browser_errors.extend(errors)
            self.browser_errors(errors)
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
        session: Optional[Session] = None,
    ) -> ScribeTask:
        """A task in the user's words, with the vault it may type from.

        What the task may use is read off its wording, in English: "Sign in to my Acme
        account." may use the login saved for the page's site and nothing else. ``allow``
        names kinds of value it may use as well (``login``, ``card``, ``address``,
        ``name``, ``email``, ``phone``, ``birth``); a wording that is not understood
        allows nothing until ``allow`` says what. No wording gives leave to use a payment
        card: that takes ``allow=["card"]``.

        ``whole_page`` gives the model the whole page instead of the form cut out of it.
        ``max_steps`` is the most pages the task sends (8 unless said). ``session`` is the
        session to use; without it the account's open one is, and is waited for.
        """
        vault = vault or Vault({})
        native = _native.Task(
            text, vault._values, vault._sites, list(allow), whole_page, max_steps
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
        session: Optional[Session] = None,
    ) -> ScribeResult:
        """Run a task on a browser until it stops: ``task(...).run(browser)``."""
        task = self.task(
            text,
            vault,
            allow=allow,
            whole_page=whole_page,
            max_steps=max_steps,
            session=session,
        )
        return task.run(browser)
