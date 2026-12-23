"""Run a Scribe task on a Playwright page.

    from blindapi.playwright import PlaywrightBrowser

    result = client.scribe.run(PlaywrightBrowser(page), "Sign in to my Acme account.", vault)

``AsyncPlaywrightBrowser`` is the same for Playwright's async API and ``AsyncBlindAPI``.
Needs Playwright 1.56 or later (``pip install "blindapi[playwright]"``).
"""

from __future__ import annotations

import json
from typing import Any, Mapping, Optional

from playwright.async_api import Error as AsyncError
from playwright.async_api import Page as AsyncPage
from playwright.sync_api import Error as SyncError
from playwright.sync_api import Page as SyncPage

from blindapi.scribe import BrowserError

#: Milliseconds given to a navigation that a click started before the next page is read.
SETTLE_MS = 300


def _snapshot(url: str, title: str, tree: str) -> str:
    """The page as Playwright MCP's `browser_snapshot` words it, which is what the device reads."""
    return f"### Page\n- Page URL: {url}\n- Page Title: {title}\n### Snapshot\n```yaml\n{tree}\n```"


def _unknown(tool: str) -> BrowserError:
    return BrowserError(f"this browser has no tool {tool}")


class PlaywrightBrowser:
    """A page of Playwright's sync API as the browser of a task.

    ``timeout`` is the seconds one call in the browser may take.
    """

    def __init__(self, page: SyncPage, *, timeout: float = 5.0):
        self.page = page
        self._timeout = timeout * 1000

    def snapshot(self) -> str:
        self.page.wait_for_load_state("load")
        tree = self.page.aria_snapshot(mode="ai")
        return _snapshot(self.page.url, self.page.title(), tree)

    def _element(self, target: str):
        return self.page.locator(f"aria-ref={target}")

    def probe(self, target: str, script: str) -> Optional[str]:
        try:
            return json.dumps(
                self._element(target).evaluate(script, timeout=self._timeout)
            )
        except SyncError:
            # An element that cannot be reached has not been looked at, and is refused.
            return None

    def call(self, tool: str, arguments: Mapping[str, Any]) -> None:
        element = self._element(arguments["target"])
        try:
            if tool == "browser_type":
                element.fill(arguments["text"], timeout=self._timeout)
            elif tool == "browser_select_option":
                element.select_option(arguments["values"], timeout=self._timeout)
            elif tool == "browser_click":
                element.click(timeout=self._timeout)
                self.page.wait_for_timeout(SETTLE_MS)
            else:
                raise _unknown(tool)
        except SyncError as error:
            raise BrowserError(error.message) from error


class AsyncPlaywrightBrowser:
    """A page of Playwright's async API as the browser of a task.

    ``timeout`` is the seconds one call in the browser may take.
    """

    def __init__(self, page: AsyncPage, *, timeout: float = 5.0):
        self.page = page
        self._timeout = timeout * 1000

    async def snapshot(self) -> str:
        await self.page.wait_for_load_state("load")
        tree = await self.page.aria_snapshot(mode="ai")
        return _snapshot(self.page.url, await self.page.title(), tree)

    def _element(self, target: str):
        return self.page.locator(f"aria-ref={target}")

    async def probe(self, target: str, script: str) -> Optional[str]:
        try:
            return json.dumps(
                await self._element(target).evaluate(script, timeout=self._timeout)
            )
        except AsyncError:
            # An element that cannot be reached has not been looked at, and is refused.
            return None

    async def call(self, tool: str, arguments: Mapping[str, Any]) -> None:
        element = self._element(arguments["target"])
        try:
            if tool == "browser_type":
                await element.fill(arguments["text"], timeout=self._timeout)
            elif tool == "browser_select_option":
                await element.select_option(arguments["values"], timeout=self._timeout)
            elif tool == "browser_click":
                await element.click(timeout=self._timeout)
                await self.page.wait_for_timeout(SETTLE_MS)
            else:
                raise _unknown(tool)
        except AsyncError as error:
            raise BrowserError(error.message) from error
