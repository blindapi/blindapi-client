"""Run a Scribe task on a Playwright page.

    from blindapi.playwright import PlaywrightBrowser

    result = client.scribe.run(PlaywrightBrowser(page), "Sign in to my Acme account.", vault)

``AsyncPlaywrightBrowser`` is the same for Playwright's async API and ``AsyncBlindAPI``.
Needs Playwright 1.59 or later (``pip install "blindapi[playwright]"``).
"""

from __future__ import annotations

import asyncio
import contextlib
import functools
import json
from typing import Any, AsyncIterator, Iterable, Iterator, Mapping, Optional

from playwright.async_api import Error as AsyncError
from playwright.async_api import Page as AsyncPage
from playwright.sync_api import Error as SyncError
from playwright.sync_api import Page as SyncPage

from blindapi import _aio, _native
from blindapi.scribe import BrowserError, Looked, MayLeave, NotGuardedError, quietly

#: Milliseconds given to a navigation that a click started before the next page is read.
SETTLE_MS = 300


def _snapshot(url: str, title: str, tree: str) -> str:
    """The page as Playwright MCP's `browser_snapshot` words it, which is what the device reads."""
    return f"### Page\n- Page URL: {url}\n- Page Title: {title}\n### Snapshot\n```yaml\n{tree}\n```"


#: Run on a frame's element, in the document around it: whether that one can reach the frame's.
#: The browser says no where they are of two origins, by their addresses or by a sandbox.
_REACHED = "(frame) => frame.contentDocument != null"


def _leaves(request) -> bool:
    """Whether a request takes a page or a frame somewhere: what a form does, and a link."""
    return request.is_navigation_request()


def _said(request) -> tuple[str, Optional[str], Optional[bytes]]:
    return request.url, request.headers.get("content-type"), request.post_data_buffer


def _unknown(tool: str) -> BrowserError:
    return BrowserError(f"this browser has no tool {tool}")


#: Run on the field that was looked at: writes a text into that one, in its own document, and says
#: whether it did. The browser's own `fill` types it wherever the focus is by then, which a page or
#: a frame in it can move.
WRITE: str = _native.write()


def _arrived(said: Any) -> None:
    if said != "written":
        raise BrowserError(str(said))


def _in_time(seconds: float, call: Any, *arguments: Any) -> Any:
    """What a call of Playwright's sync API gives, or a `TimeoutError`: those that run a script in
    a page have no limit of their own, and a page can keep the answer back for ever. Each is a task
    on the loop that Playwright runs in this thread, which is ended when the time is up."""
    loop = asyncio.get_running_loop()
    before, ours = asyncio.all_tasks(loop), []
    # (Nothing else runs on the loop between here and the call.)
    seen = loop.call_soon(lambda: ours.extend(asyncio.all_tasks(loop) - before))
    timer = loop.call_later(seconds, lambda: [task.cancel() for task in ours])
    try:
        return call(*arguments)
    except asyncio.CancelledError:
        raise TimeoutError from None
    finally:
        seen.cancel()
        timer.cancel()


def _documents(addresses: Iterable[str]) -> list[str]:
    """Without the part from ``#`` on, which a page may change as it scrolls, and a look scrolls."""
    return [address.split("#", 1)[0] for address in addresses]


class PlaywrightBrowser:
    """A page of Playwright's sync API as the browser of a task.

    ``timeout`` is how many seconds each step of a look at a control, or of a call on it, may
    take. Reading the page can take longer: Playwright's own limits hold for that. A call that ran
    out of time may still do its work on that control afterwards.
    """

    def __init__(self, page: SyncPage, *, timeout: float = 5.0):
        self.page = page
        self._timeout = timeout * 1000
        #: What ``guard`` asks of the browser's requests, and where it is on: the pages and the
        #: context, each with the hook put there.
        self._hook: Any = None
        self._hooked: list[tuple[Any, Any]] = []
        #: The elements that were looked at on this page as it was read last, by the browser's
        #: reference: what a call is made on.
        self._looked_at: dict[str, Any] = {}

    def snapshot(self) -> str:
        return quietly(self._read)

    def _read(self) -> str:
        self._looked_at = {}
        self.page.wait_for_load_state("load")
        tree = self.page.aria_snapshot(mode="ai")
        return _snapshot(self.page.url, self._timed(self.page.title), tree)

    def _timed(self, call: Any, *arguments: Any) -> Any:
        return _in_time(self._timeout / 1000, call, *arguments)

    def _element(self, target: str):
        return self.page.locator(f"aria-ref={target}")

    def probe(self, target: str, script: str) -> Optional[str]:
        self._looked_at.pop(target, None)
        try:
            element = self._element(target).element_handle(timeout=self._timeout)
            # (Even this a page can answer wrongly. But an element gets into a frame's script
            # only where it is in that frame or in another of the same origin, whatever the page says.)
            around = [self._timed(element.owner_frame)]
            while around[-1] is not None:
                around.append(around[-1].parent_frame)
            frames = [frame for frame in around if frame is not None]
            if not frames:
                return None
            addresses = [frame.url for frame in frames]
            said = json.dumps(self._timed(frames[0].evaluate, script, element))
            within = [self._timed(frame.frame_element) for frame in frames[:-1]]
            reached = [self._timed(one.evaluate, _REACHED) is True for one in within] + [True]
            if _documents(addresses) != _documents(frame.url for frame in frames):
                # It went elsewhere meanwhile.
                return None
            self._looked_at[target] = element
            return Looked(said, [address if one else "null" for address, one in zip(addresses, reached)])
        except (SyncError, TimeoutError):
            # An element that cannot be reached has not been looked at, and is refused.
            return None

    def call(self, tool: str, arguments: Mapping[str, Any]) -> None:
        self._ask_first()
        quietly(lambda: self._make(tool, arguments))

    def _make(self, tool: str, arguments: Mapping[str, Any]) -> None:
        element = self._looked_at.get(arguments["target"])
        if element is None:
            raise BrowserError("The control was not found.")
        if tool == "browser_type":
            for state in ("visible", "editable"):
                element.wait_for_element_state(state, timeout=self._timeout)
            _arrived(self._timed(element.evaluate, WRITE, arguments["text"]))
        elif tool == "browser_select_option":
            element.select_option(arguments["values"], timeout=self._timeout)
        elif tool == "browser_click":
            element.click(timeout=self._timeout)
            self.page.wait_for_timeout(SETTLE_MS)
        else:
            raise _unknown(tool)

    @contextlib.contextmanager
    def guard(self, may_leave: MayLeave) -> Iterator[None]:
        """See ``ScribeTask.guard``. The hook is on the page, whose own routes would come before
        its context's, and on the context, for the windows the page opens. Other pages'
        requests, and all that may go, are left to the program's own routes."""

        def hook(route, request) -> None:
            if _leaves(request) and self._sent_by_ours(request) and not may_leave(*_said(request)):
                # (Called off, the page stays where it is; a failed one leaves an error page.)
                with contextlib.suppress(SyncError):
                    route.abort("aborted")
                return
            with contextlib.suppress(SyncError):
                route.fallback()

        self._hook = hook
        try:
            self._ask_first()
            yield
        finally:
            self._hook = None
            while self._hooked:
                self._off(*self._hooked.pop())

    def _sent_by_ours(self, request) -> bool:
        try:
            return self._ours(request.frame.page)
        except SyncError:
            # A window that is only being opened: it has no page to name yet.
            return True

    def _ours(self, page: Optional[SyncPage]) -> bool:
        while page is not None and page != self.page:
            page = page.opener()
        return page is not None

    def _off(self, place, hook) -> None:
        # (A page or a browser that is closed by now has no hook to take off.)
        with contextlib.suppress(SyncError):
            place.unroute("**/*", hook)

    def _ask_first(self) -> None:
        """The hook is put on anew: of several routes the one added last is asked first, and the
        program may have added one since."""
        if self._hook is None:
            return
        quietly(self._put_first, NotGuardedError)

    def _put_first(self) -> None:
        context, before = self.page.context, list(self._hooked)
        pages = [page for page in context.pages if self._ours(page)]
        for place in [context, *pages]:
            # One of its own each time: the new one is there before the old one goes.
            hook = functools.partial(self._hook)
            # (Noted first: one that fails may be there all the same.)
            self._hooked.append((place, hook))
            try:
                place.route("**/*", hook)
            except SyncError:
                # A window that was closed meanwhile sends nothing. Any other has to be held.
                if place is context or place is self.page or not place.is_closed():
                    raise
                continue
        for placed in before:
            self._hooked.remove(placed)
            self._off(*placed)


class AsyncPlaywrightBrowser:
    """A page of Playwright's async API as the browser of a task.

    ``timeout`` is how many seconds each step of a call on a control may take; a look at a
    control may take twice that as a whole. Reading the page can take longer: Playwright's own
    limits hold for that. A call that ran out of time may still do its work on that control
    afterwards.
    """

    def __init__(self, page: AsyncPage, *, timeout: float = 5.0):
        self.page = page
        self._timeout = timeout * 1000
        #: What ``guard`` asks of the browser's requests, and where it is on: the pages and the
        #: context, each with the hook put there.
        self._hook: Any = None
        self._hooked: list[tuple[Any, Any]] = []
        #: The elements that were looked at on this page as it was read last, by the browser's
        #: reference: what a call is made on.
        self._looked_at: dict[str, Any] = {}

    async def snapshot(self) -> str:
        return await _aio.quietly(self._read)

    async def _read(self) -> str:
        self._looked_at = {}
        await self.page.wait_for_load_state("load")
        tree = await self.page.aria_snapshot(mode="ai")
        title = await asyncio.wait_for(self.page.title(), self._timeout / 1000)
        return _snapshot(self.page.url, title, tree)

    def _element(self, target: str):
        return self.page.locator(f"aria-ref={target}")

    async def probe(self, target: str, script: str) -> Optional[str]:
        self._looked_at.pop(target, None)
        try:
            # (A page can keep an answer back for ever.)
            return await asyncio.wait_for(self._look(target, script), 2 * self._timeout / 1000)
        except (AsyncError, asyncio.TimeoutError):
            # An element that cannot be reached has not been looked at, and is refused.
            return None

    async def _look(self, target: str, script: str) -> Optional[str]:
        element = await self._element(target).element_handle(timeout=self._timeout)
        # (See ``PlaywrightBrowser.probe``.)
        around = [await element.owner_frame()]
        while around[-1] is not None:
            around.append(around[-1].parent_frame)
        frames = [frame for frame in around if frame is not None]
        if not frames:
            return None
        addresses = [frame.url for frame in frames]
        said = json.dumps(await frames[0].evaluate(script, element))
        reached = [await (await frame.frame_element()).evaluate(_REACHED) is True for frame in frames[:-1]] + [True]
        if _documents(addresses) != _documents(frame.url for frame in frames):
            return None
        self._looked_at[target] = element
        return Looked(said, [address if one else "null" for address, one in zip(addresses, reached)])

    async def call(self, tool: str, arguments: Mapping[str, Any]) -> None:
        await self._ask_first()
        await _aio.quietly(lambda: self._make(tool, arguments))

    async def _make(self, tool: str, arguments: Mapping[str, Any]) -> None:
        element = self._looked_at.get(arguments["target"])
        if element is None:
            raise BrowserError("The control was not found.")
        if tool == "browser_type":
            for state in ("visible", "editable"):
                await element.wait_for_element_state(state, timeout=self._timeout)
            _arrived(await asyncio.wait_for(element.evaluate(WRITE, arguments["text"]), self._timeout / 1000))
        elif tool == "browser_select_option":
            await element.select_option(arguments["values"], timeout=self._timeout)
        elif tool == "browser_click":
            await element.click(timeout=self._timeout)
            await self.page.wait_for_timeout(SETTLE_MS)
        else:
            raise _unknown(tool)

    @contextlib.asynccontextmanager
    async def guard(self, may_leave: MayLeave) -> AsyncIterator[None]:
        """See ``PlaywrightBrowser.guard``."""

        async def hook(route, request) -> None:
            if _leaves(request) and await self._sent_by_ours(request) and not may_leave(*_said(request)):
                # (Called off, the page stays where it is; a failed one leaves an error page.)
                with contextlib.suppress(AsyncError):
                    await route.abort("aborted")
                return
            with contextlib.suppress(AsyncError):
                await route.fallback()

        self._hook = hook
        try:
            await self._ask_first()
            yield
        finally:
            self._hook = None
            while self._hooked:
                await self._off(*self._hooked.pop())

    async def _sent_by_ours(self, request) -> bool:
        try:
            return await self._ours(request.frame.page)
        except AsyncError:
            # A window that is only being opened: it has no page to name yet.
            return True

    async def _ours(self, page: Optional[AsyncPage]) -> bool:
        while page is not None and page != self.page:
            page = await page.opener()
        return page is not None

    async def _off(self, place, hook) -> None:
        with contextlib.suppress(AsyncError):
            await place.unroute("**/*", hook)

    async def _ask_first(self) -> None:
        if self._hook is None:
            return
        await _aio.quietly(self._put_first, NotGuardedError)

    async def _put_first(self) -> None:
        context, before = self.page.context, list(self._hooked)
        pages = [page for page in context.pages if await self._ours(page)]
        for place in [context, *pages]:
            # One of its own each time: the new one is there before the old one goes.
            hook = functools.partial(self._hook)
            # (Noted first: one that fails may be there all the same.)
            self._hooked.append((place, hook))
            try:
                await place.route("**/*", hook)
            except AsyncError:
                # A window that was closed meanwhile sends nothing. Any other has to be held.
                if place is context or place is self.page or not place.is_closed():
                    raise
                continue
        for placed in before:
            self._hooked.remove(placed)
            await self._off(*placed)
