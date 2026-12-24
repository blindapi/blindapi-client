"""A page that keeps an answer back doesn't stop the program: a look at it and a text written into
it end when their time is up, in real browsers."""

from __future__ import annotations

import asyncio
import os
import re
import time

import pytest

from blindapi.playwright import AsyncPlaywrightBrowser, PlaywrightBrowser, _in_time
from blindapi.scribe import PROBE, BrowserError

HOME, OTHER = "https://acme.example/", "https://other.example/f"
FIELD = "<label>Name <input></label>"
FRAME = {HOME: f"<iframe src='{OTHER}'></iframe>"}
LIMIT = 1.5
#: Pages whose own script gets in the way: of the look, where `parent` leads round in a circle or
#: never gives anything, and of the text, whose event never ends.
PAGES = {
    "round in a circle": {**FRAME, OTHER: "<script>Object.defineProperty(window, 'parent', {get: () => window})</script>" + FIELD},
    "a look without an end": {**FRAME, OTHER: "<script>Object.defineProperty(window, 'parent', {get() { for (;;); }})</script>" + FIELD},
    "a text without an end": {HOME: "<label>Name <input oninput='for (;;);'></label>"},
}


def field(snapshot: str) -> str:
    return re.search(r'textbox "Name" \[ref=(\w+)\]', snapshot)[1]


def sync(answerer: str, pages: dict[str, str]):
    from playwright.sync_api import sync_playwright

    with sync_playwright() as playwright:
        chosen = getattr(playwright, answerer)
        if not os.path.exists(chosen.executable_path):
            pytest.skip(f"{answerer} is not installed")
        running = chosen.launch()
        page = running.new_page()
        page.route("**/*", lambda route: route.fulfill(content_type="text/html", body=pages.get(route.request.url, "")))
        page.goto(HOME)
        browser = PlaywrightBrowser(page, timeout=LIMIT)
        target = field(browser.snapshot())
        begun, said = time.monotonic(), None
        look = browser.probe(target, PROBE)
        try:
            browser.call("browser_type", {"target": target, "text": "made-up"})
        except BrowserError as error:
            said = str(error)
        took = time.monotonic() - begun
        running.close()
    return look, said, took


async def awaited(answerer: str, pages: dict[str, str]):
    from playwright.async_api import async_playwright

    async def serve(route):
        await route.fulfill(content_type="text/html", body=pages.get(route.request.url, ""))

    async with async_playwright() as playwright:
        chosen = getattr(playwright, answerer)
        if not os.path.exists(chosen.executable_path):
            pytest.skip(f"{answerer} is not installed")
        running = await chosen.launch()
        page = await running.new_page()
        await page.route("**/*", serve)
        await page.goto(HOME)
        browser = AsyncPlaywrightBrowser(page, timeout=LIMIT)
        target = field(await browser.snapshot())
        begun, said = time.monotonic(), None
        look = await browser.probe(target, PROBE)
        try:
            await browser.call("browser_type", {"target": target, "text": "made-up"})
        except BrowserError as error:
            said = str(error)
        took = time.monotonic() - begun
        await running.close()
    return look, said, took


@pytest.mark.parametrize("answerer", ["chromium", "firefox", "webkit"])
@pytest.mark.parametrize("asynchronous", [False, True])
def test_a_look_and_a_text_end_when_their_time_is_up(answerer, asynchronous):
    for how, pages in PAGES.items():
        look, said, took = asyncio.run(awaited(answerer, pages)) if asynchronous else sync(answerer, pages)
        if how == "a text without an end":
            assert look and said == "Timeout exceeded.", how
        elif look is None:
            # Not looked at, and so nothing is typed there.
            assert said == "The control was not found.", how
        else:
            # (A look may find its way out of the circle. It's still another site's frame.)
            assert how == "round in a circle" and look.frames[0] == "null", how
        # (The async look has twice the limit. The rest is room for a machine that is busy.)
        assert took < 2 * LIMIT + 6, how


@pytest.mark.parametrize("answerer", ["chromium", "firefox", "webkit"])
def test_the_look_itself_finds_its_way_out_of_a_circle(answerer):
    """Without the adapter's limit, which would hide it."""
    from playwright.sync_api import sync_playwright

    pages = PAGES["round in a circle"]
    with sync_playwright() as playwright:
        chosen = getattr(playwright, answerer)
        if not os.path.exists(chosen.executable_path):
            pytest.skip(f"{answerer} is not installed")
        running = chosen.launch()
        page = running.new_page()
        page.route("**/*", lambda route: route.fulfill(content_type="text/html", body=pages.get(route.request.url, "")))
        page.goto(HOME)
        field = page.frame_locator("iframe").locator("input").element_handle()
        # (Raises a `TimeoutError` where it doesn't answer.)
        assert _in_time(10, field.evaluate, PROBE) is None
        running.close()
