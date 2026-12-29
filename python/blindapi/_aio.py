"""The same client for ``asyncio``.

Every call that waits runs the blocking client on a thread beside the event loop (the extension
lets go of the interpreter while it waits on the network or makes keys), and every callback is called
back on the event loop.
"""

from __future__ import annotations

import asyncio
import concurrent.futures
import contextlib
import contextvars
import os
import threading
from typing import (
    Any,
    AsyncContextManager,
    AsyncIterator,
    Awaitable,
    Callable,
    Iterable,
    Literal,
    Mapping,
    Optional,
    Protocol,
    Sequence,
    TypeVar,
    Union,
)

from blindapi import _native
from blindapi.store import Store
from blindapi._client import DEFAULT_HOME, BlindAPI, RestUpload, Transport, _Home
from blindapi._native import Session, SignInOffer
from blindapi.scribe import (
    PROBE,
    UNREADABLE,
    BrowserError,
    Call,
    HeldBack,
    NotGuardedError,
    ScribeResult,
    ScribeTask,
    Step,
    Stop,
    _Tally,
)
from blindapi._text import Found, TextModel, TextProgress
from blindapi.amber import Embedding
from blindapi.cascade import Cascade, Label, Sorted, Taught
from blindapi.errors import UnusableError
from blindapi.types import KeysHeld, SetupProgress, SignedIn, Usage, Vault

AsyncLook = Callable[[str, str], Awaitable[Optional[str]]]


T = TypeVar("T")


class AsyncBrowser(Protocol):
    """``blindapi.scribe.Browser`` with awaitable methods."""

    async def snapshot(self) -> str: ...

    async def probe(self, target: str, script: str) -> Optional[str]: ...

    async def call(self, tool: str, arguments: Mapping[str, Any]) -> None: ...


#: The event loop a call was awaited on, for a callback that fires on the thread the
#: call runs on (whose context is a copy of the awaiting task's).
_LOOP: contextvars.ContextVar[Optional[asyncio.AbstractEventLoop]] = contextvars.ContextVar(
    "blindapi_loop", default=None
)


async def _to_thread(function, /, *args, **kwargs):
    """``asyncio.to_thread``, with the loop noted for callbacks the call was not handed."""
    _LOOP.set(asyncio.get_running_loop())
    return await asyncio.to_thread(function, *args, **kwargs)


def _on_the_loop_of_the_call(callback: Optional[Callable[[Any], None]]):
    """A callback given once, when the client is made, and called from whatever
    thread a later call runs on: it runs on the event loop that call was awaited on. The
    rest of a device's keys goes up on a thread of its own, which hears of no loop, so the
    last one seen is kept."""
    if callback is None:
        return None
    seen: list[asyncio.AbstractEventLoop] = []

    def heard(event) -> None:
        loop = _LOOP.get()
        if loop is not None:
            seen[:] = [loop]
        if seen and not seen[0].is_closed():
            seen[0].call_soon_threadsafe(callback, event)

    return heard


def _on_loop(callback: Optional[Callable[[Any], None]]):
    """A callback for another thread that runs ``callback`` on this event loop."""
    if callback is None:
        return None
    loop = asyncio.get_running_loop()
    return lambda event: loop.call_soon_threadsafe(callback, event)


class AsyncDevice:
    def __init__(self, client: BlindAPI):
        self._device = client.device
        self.home = client.device.home

    async def set_up(
        self,
        on_progress: Optional[Callable[[SetupProgress], None]] = None,
        *,
        models: Optional[Sequence[str]] = None,
        rest: Literal["background", "wait", "later"] = "background",
    ) -> None:
        """See ``Device.set_up``."""
        await _to_thread(
            self._device.set_up, _on_loop(on_progress), models=models, rest=rest
        )

    async def send_rest(
        self,
        on_progress: Optional[Callable[[SetupProgress], None]] = None,
        *,
        again: bool = False,
        wait: bool = True,
    ) -> RestUpload:
        """See ``Device.send_rest``."""
        return await _to_thread(
            self._device.send_rest, _on_loop(on_progress), again=again, wait=wait
        )

    async def renewal_due(self, model: Optional[str] = None) -> Optional[str]:
        """See ``Device.renewal_due``."""
        return await _to_thread(self._device.renewal_due, model)

    async def renew(
        self,
        on_progress: Optional[Callable[[SetupProgress], None]] = None,
        *,
        model: Optional[str] = None,
        at_once: bool = False,
    ) -> bool:
        """See ``Device.renew``."""
        return await _to_thread(self._device.renew, _on_loop(on_progress), model=model, at_once=at_once)

    @property
    def rest(self) -> Optional[RestUpload]:
        """The rest of the keys on its way (``Device.rest``); its ``wait`` blocks."""
        return self._device.rest

    async def keys(self) -> Optional[KeysHeld]:
        return await _to_thread(self._device.keys)

    def __repr__(self) -> str:
        return f"Async{self._device!r}"


class AsyncSessions:
    def __init__(self, client: BlindAPI):
        self._sessions = client.sessions

    async def current(self) -> Optional[Session]:
        return await _to_thread(self._sessions.current)

    async def follow(self, session: Session) -> Session:
        return await _to_thread(self._sessions.follow, session)

    async def end(self, session: Optional[Session] = None) -> None:
        await _to_thread(self._sessions.end, session)


async def quietly(work: Callable[[], Awaitable[T]], kind: type[Exception] = BrowserError) -> T:
    """``blindapi.scribe.quietly`` for a driver that is awaited."""
    try:
        return await work()
    except NotGuardedError as error:
        failed, said = NotGuardedError, _native.trouble(str(error))
    except BrowserError as error:
        failed, said = kind, _native.trouble(str(error))
    except Exception as error:  # noqa: BLE001 - whatever a driver raises, it may have the values in it
        failed, said = kind, _native.trouble(f"{type(error).__name__}: {error}")
    raise failed(said)


class _Quiet:
    """A browser whose errors are ours."""

    def __init__(self, browser: AsyncBrowser):
        self._browser = browser

    async def snapshot(self) -> str:
        return await quietly(self._browser.snapshot)

    async def probe(self, target: str, script: str) -> Optional[str]:
        return await quietly(lambda: self._browser.probe(target, script))

    async def call(self, tool: str, arguments: Mapping[str, Any]) -> None:
        return await quietly(lambda: self._browser.call(tool, arguments))


@contextlib.asynccontextmanager
async def _nothing():
    yield


class AsyncScribeTask:
    """``ScribeTask`` for ``asyncio``: the same task, with awaitable steps."""

    def __init__(self, task: ScribeTask):
        self._task = task
        #: A step is running on a thread, which has the task to itself until it is through; and
        #: what the task said of itself before.
        self._stepping = False
        self._said_before: Optional[tuple] = None

    def _now(self) -> tuple:
        """What the task says of itself. Never waited for here: the step that has the task
        may be waiting for this event loop."""
        if not self._stepping:
            self._said_before = (self._task.stopped, self._task.pages_sent, self._task.allowed, self._task.said)
        assert self._said_before is not None
        return self._said_before

    def _between_steps(self) -> None:
        if self._stepping:
            raise UnusableError("a step of this task is under way: wait for it first")

    async def step(
        self,
        snapshot: str,
        look: Optional[AsyncLook] = None,
        *,
        facts: Optional[Mapping[str, str]] = None,
    ) -> Step:
        """See ``ScribeTask.step``; ``look`` is awaited on this event loop. A step that is
        called off (cancelled) ends at its next look or request, and the task with it: its page
        may have been sent, and it is not sent again."""
        self._between_steps()
        self._now()
        loop, called_off = asyncio.get_running_loop(), threading.Event()

        def watch(target: str, script: str) -> Optional[str]:
            looking = asyncio.run_coroutine_threadsafe(look(target, script), loop)
            while not called_off.is_set():
                with contextlib.suppress(concurrent.futures.TimeoutError):
                    return looking.result(0.1)
                if looking.done():
                    return looking.result()
            looking.cancel()
            raise asyncio.CancelledError

        beginning, begun = threading.Lock(), False

        def step() -> Step:
            nonlocal begun
            with beginning:
                if called_off.is_set():
                    raise asyncio.CancelledError
                begun = True
            try:
                return self._task._stepped(snapshot, watch if look else None, facts, called_off.is_set)
            finally:
                self._stepping = False

        self._stepping = True
        try:
            return await _to_thread(step)
        except asyncio.CancelledError:
            with beginning:
                called_off.set()
                if not begun:
                    # No thread was free for it, and none will take it up now.
                    self._stepping = False
            raise

    async def press_refused(self, call: Call, look: AsyncLook) -> Optional[HeldBack]:
        """See ``ScribeTask.press_refused``; ``look`` is awaited."""
        self._between_steps()
        return self._task._pressed(call, await look(call.arguments["target"], PROBE))

    def guard(self, browser: AsyncBrowser) -> AsyncContextManager[None]:
        """See ``ScribeTask.guard``: ``async with task.guard(browser):``."""
        self._between_steps()
        guard = getattr(browser, "guard", None)
        return guard(self._task._native.leaving().may_leave) if guard else _nothing()

    def browser_errors(self, errors: Sequence[str]) -> list[str]:
        """See ``ScribeTask.browser_errors``."""
        self._between_steps()
        return self._task.browser_errors(errors)

    async def run(self, browser: AsyncBrowser) -> ScribeResult:
        """Run the task on a browser until it stops: see ``ScribeTask.run``."""
        try:
            snapshot: Optional[str] = await browser.snapshot()
        except Exception:  # noqa: BLE001 - see `quietly`
            snapshot = None
        if snapshot is None:
            raise BrowserError(UNREADABLE)
        async with self._guarded(browser):
            return await self._run(_Quiet(browser), snapshot, _Tally())

    @contextlib.asynccontextmanager
    async def _guarded(self, browser: AsyncBrowser) -> AsyncIterator[None]:
        async def put_on() -> AsyncContextManager[None]:
            guard = self.guard(browser)
            await guard.__aenter__()
            return guard

        guard = await quietly(put_on, NotGuardedError)
        try:
            yield
        finally:
            await quietly(lambda: guard.__aexit__(None, None, None))

    async def _run(self, browser: AsyncBrowser, snapshot: str, tally: _Tally) -> ScribeResult:
        while True:
            step = await self.step(snapshot, browser.probe)
            if isinstance(step, Stop):
                return tally.result(step, self._task._native)
            tally.held_back.extend(step.held_back)
            errors = []
            for call in step.calls:
                if call.look_again:
                    refused = await self.press_refused(call, browser.probe)
                    if refused is not None:
                        tally.held_back.append(refused)
                        continue
                try:
                    await browser.call(call.tool, call.arguments)
                    tally.calls += 1
                except BrowserError as error:
                    # The model reads what went wrong and tries again.
                    errors.append(f"{call.action}: {error}")
            tally.browser_errors.extend(self.browser_errors(errors))
            snapshot = await browser.snapshot()

    @property
    def stopped(self) -> Optional[Stop]:
        return self._now()[0]

    @property
    def pages_sent(self) -> int:
        return self._now()[1]

    @property
    def allowed(self) -> tuple[str, ...]:
        return self._now()[2]

    @property
    def said(self):
        return self._now()[3]

    def __repr__(self) -> str:
        stopped, pages, _, _ = self._now()
        return f"AsyncScribeTask({stopped.reason if stopped else 'running'}, {pages} pages sent)"


class AsyncScribe:
    """``client.scribe`` for ``asyncio``."""

    def __init__(self, client: BlindAPI):
        self._scribe = client.scribe

    @property
    def release(self) -> str:
        return self._scribe.release

    async def session(
        self,
        on_update: Optional[Callable[[Session], None]] = None,
        *,
        wait: bool = True,
    ) -> Session:
        """See ``Scribe.session``."""
        return await _to_thread(
            self._scribe.session, _on_loop(on_update), wait=wait
        )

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
    ) -> AsyncScribeTask:
        """See ``Scribe.task``."""
        return AsyncScribeTask(
            self._scribe.task(
                text,
                vault,
                allow=allow,
                whole_page=whole_page,
                max_steps=max_steps,
                submit=submit,
                session=session,
            )
        )

    async def run(
        self,
        browser: AsyncBrowser,
        text: str,
        vault: Optional[Vault] = None,
        *,
        allow: Sequence[str] = (),
        whole_page: bool = False,
        max_steps: Optional[int] = None,
        submit: bool = True,
        session: Optional[Session] = None,
    ) -> ScribeResult:
        """Run a task on a browser until it stops: ``await task(...).run(browser)``."""
        task = self.task(
            text,
            vault,
            allow=allow,
            whole_page=whole_page,
            max_steps=max_steps,
            submit=submit,
            session=session,
        )
        return await task.run(browser)


class _AsyncTextModel:
    """A model that reads a text, for ``asyncio``."""

    def __init__(self, model: TextModel):
        self._model = model

    @property
    def release(self) -> str:
        return self._model.release

    async def session(
        self,
        on_update: Optional[Callable[[Session], None]] = None,
        *,
        wait: bool = True,
    ) -> Session:
        """See ``Model.session``."""
        return await _to_thread(
            self._model.session, _on_loop(on_update), wait=wait
        )

    async def find(
        self,
        text: str,
        on_progress: Optional[Callable[[TextProgress], None]] = None,
        *,
        session: Optional[Session] = None,
    ) -> Found:
        """See ``Tacet.find`` and ``Heron.find``."""
        return await _to_thread(
            self._model.find, text, _on_loop(on_progress), session=session
        )

    async def find_again_by_hand(
        self,
        text: str,
        on_progress: Optional[Callable[[TextProgress], None]] = None,
        *,
        session: Optional[Session] = None,
    ) -> Found:
        """For a person, one text at a time, and never in a loop: see
        ``Tacet.find_again_by_hand``."""
        return await _to_thread(
            self._model.find_again_by_hand, text, _on_loop(on_progress), session=session
        )


class AsyncTacet(_AsyncTextModel):
    """``client.tacet`` for ``asyncio``."""

    def __init__(self, client: BlindAPI):
        super().__init__(client.tacet)
        #: The fast one of the two models offered for this job.
        self.fast = _AsyncTextModel(client.tacet.fast)


class AsyncHeron(_AsyncTextModel):
    """``client.heron`` for ``asyncio``."""

    def __init__(self, client: BlindAPI):
        super().__init__(client.heron)
        #: The fast one of the two models offered for this job.
        self.fast = _AsyncTextModel(client.heron.fast)


class AsyncCascade:
    """``client.cascade`` for ``asyncio``."""

    #: The fast one of the two models offered for this job.
    fast: "AsyncCascade"

    def __init__(self, client: BlindAPI, model: Optional[Cascade] = None):
        self._model = model or client.cascade
        if model is None:
            self.fast = AsyncCascade(client, client.cascade.fast)

    @property
    def release(self) -> str:
        return self._model.release

    async def session(
        self,
        on_update: Optional[Callable[[Session], None]] = None,
        *,
        wait: bool = True,
    ) -> Session:
        """See ``Model.session``."""
        return await _to_thread(
            self._model.session, _on_loop(on_update), wait=wait
        )

    async def teach(
        self,
        name: str,
        labels: Iterable[Union[Label, Mapping]],
        on_progress: Optional[Callable[[TextProgress], None]] = None,
        *,
        session: Optional[Session] = None,
    ) -> Taught:
        """See ``Cascade.teach``."""
        return await _to_thread(
            self._model.teach, name, list(labels), _on_loop(on_progress), session=session
        )

    async def classify(
        self,
        name: str,
        text: str,
        *,
        most: int = 1,
        session: Optional[Session] = None,
    ) -> Optional[Sorted]:
        """See ``Cascade.classify``."""
        return await _to_thread(
            self._model.classify, name, text, most=most, session=session
        )

    async def classify_again_by_hand(
        self,
        name: str,
        text: str,
        *,
        most: int = 1,
        session: Optional[Session] = None,
    ) -> Optional[Sorted]:
        """For a person, one text at a time, and never in a loop: see
        ``Cascade.classify_again_by_hand``."""
        return await _to_thread(
            self._model.classify_again_by_hand, name, text, most=most, session=session
        )

    async def labels(self, name: str) -> Optional[tuple[str, ...]]:
        return await _to_thread(self._model.labels, name)

    async def forget(self, name: str) -> None:
        await _to_thread(self._model.forget, name)


class AsyncAmber:
    """``client.amber`` for ``asyncio``."""

    def __init__(self, client: BlindAPI):
        self._model = client.amber

    @property
    def release(self) -> str:
        return self._model.release

    async def session(
        self,
        on_update: Optional[Callable[[Session], None]] = None,
        *,
        wait: bool = True,
    ) -> Session:
        """See ``Model.session``."""
        return await _to_thread(
            self._model.session, _on_loop(on_update), wait=wait
        )

    async def embed(
        self, text: str, *, session: Optional[Session] = None
    ) -> Optional[Embedding]:
        """See ``Amber.embed``."""
        return await _to_thread(self._model.embed, text, session=session)

    async def embed_again_by_hand(
        self, text: str, *, session: Optional[Session] = None
    ) -> Optional[Embedding]:
        """For a person, one text at a time, and never in a loop: see
        ``Amber.embed_again_by_hand``."""
        return await _to_thread(self._model.embed_again_by_hand, text, session=session)


class AsyncBlindAPI:
    """``BlindAPI`` for ``asyncio``: the same arguments, the same names, awaitable calls."""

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
        self._client = BlindAPI(
            base_url,
            api_key=api_key,
            token=token,
            home=home,
            store=store,
            transport=transport,
            keys_at_once=keys_at_once,
            # Called back on the event loop of the call that set the device up.
            on_set_up=_on_the_loop_of_the_call(on_set_up),
            on_session=_on_the_loop_of_the_call(on_session),
            end_session_at_exit=end_session_at_exit,
            progress=progress,
        )
        self.base_url = self._client.base_url
        self.device = AsyncDevice(self._client)
        self.sessions = AsyncSessions(self._client)
        self.scribe = AsyncScribe(self._client)
        self.tacet = AsyncTacet(self._client)
        self.heron = AsyncHeron(self._client)
        self.cascade = AsyncCascade(self._client)
        self.amber = AsyncAmber(self._client)

    async def aclose(self) -> None:
        """See ``BlindAPI.close``."""
        await _to_thread(self._client.close)

    async def __aenter__(self) -> "AsyncBlindAPI":
        return self

    async def __aexit__(self, kind, error, trace) -> None:
        await _to_thread(self._client.__exit__, kind, error, trace)

    @property
    def token(self) -> Optional[str]:
        return self._client.token

    @property
    def signed_in(self) -> bool:
        return self._client.signed_in

    async def sign_in(
        self,
        on_offer: Optional[Callable[[SignInOffer], None]] = None,
        *,
        name: Optional[str] = None,
        keep: bool = True,
    ) -> SignedIn:
        """See ``BlindAPI.sign_in``; ``on_offer`` is called on this event loop."""
        if on_offer is None:
            return await _to_thread(self._client.sign_in, name=name, keep=keep)
        offer = await self.begin_sign_in(name=name)
        on_offer(offer)
        return await self.finish_sign_in(offer, keep=keep)

    async def begin_sign_in(self, *, name: Optional[str] = None) -> SignInOffer:
        return await _to_thread(self._client.begin_sign_in, name=name)

    async def finish_sign_in(
        self,
        offer: SignInOffer,
        on_wait: Optional[Callable[[int], None]] = None,
        *,
        keep: bool = True,
    ) -> SignedIn:
        return await _to_thread(self._client.finish_sign_in, offer, _on_loop(on_wait), keep=keep)

    async def sign_out(self) -> None:
        await _to_thread(self._client.sign_out)

    async def usage(self) -> Usage:
        return await _to_thread(self._client.usage)

    def __repr__(self) -> str:
        return f"Async{self._client!r}"
