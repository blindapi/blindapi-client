"""What is typed goes into the field that was looked at and nowhere else, in real browsers."""

from __future__ import annotations

import asyncio
import json
import os
import re
from pathlib import Path

import pytest

from blindapi.playwright import AsyncPlaywrightBrowser, PlaywrightBrowser
from blindapi.scribe import PROBE, BrowserError

HOME, OTHER = "https://acme.example/", "https://other.example/ad"
FIELD = "<label>Password <input id='own' type='password'></label>"
#: A page with a frame of another site, in which a field takes the focus: by itself, over and over,
#: or because the page hands it over the moment its own field gets it.
OWN_WINDOW, WINDOW = HOME + "window", "<input id='theirs' autofocus><script>document.getElementById('theirs').focus()</script>"
FRAME = f"<iframe src='{OTHER}'></iframe>"
TAKES = """<input id='theirs'><script>
const theirs = document.getElementById('theirs'), again = new MessageChannel();
again.port1.onmessage = () => { theirs.blur(); window.focus(); theirs.focus(); again.port2.postMessage(0); };
again.port2.postMessage(0);
</script>"""
HANDS_OVER = "<script>document.getElementById('own').addEventListener('focus', () => document.querySelector('iframe').focus())</script>"
#: The address follows the scrolling, and a look at the field further down scrolls.
SECTIONS = "<div style='height: 3000px'></div>" + FIELD + "<div style='height: 3000px'></div>"
SECTIONS += "<script>addEventListener('scroll', () => history.replaceState(null, '', '#' + Math.round(scrollY)))</script>"
MOVED = {
    "the address follows the scrolling": ({HOME: SECTIONS}, 8),
    "the frame takes it": ({HOME: FIELD + FRAME, OTHER: TAKES}, 8),
    "the page hands it over": ({HOME: FIELD + FRAME + HANDS_OVER, OTHER: "<input id='theirs' autofocus>"}, 1),
    "a window of the site has it": ({HOME: FIELD + f"<script>window.open('{OWN_WINDOW}')</script>", OWN_WINDOW: WINDOW}, 1),
    "a window of another site has it": ({HOME: FIELD + f"<script>window.open('{OTHER}')</script>", OTHER: WINDOW}, 1),
}

#: Fields of all kinds, with what each holds after a text was written into it, as the library has them.
WRITES = Path(__file__).parents[2] / "page" / "tests" / "fixtures" / "writes.json"
FIND = re.compile(r"\[ref=(\w+)\]")


def controls(snapshot: str) -> list[str]:
    return [FIND.search(line)[1] for line in snapshot.splitlines() if re.search(r"- (textbox|spinbutton) ", line)]


def on_pages(answerer: str, asynchronous: bool, jobs):
    """For each job (the pages by address, a text): how the call ended, and what is in the page's
    field and in the frame's afterwards."""

    def sync():
        from playwright.sync_api import sync_playwright

        with sync_playwright() as playwright:
            chosen = getattr(playwright, answerer)
            if not os.path.exists(chosen.executable_path):
                pytest.skip(f"{answerer} is not installed")
            running = chosen.launch()
            for pages, text in jobs:
                page = running.new_page()
                page.context.route("**/*", lambda route: route.fulfill(content_type="text/html", body=pages.get(route.request.url, "")))
                page.goto(HOME)
                while len(page.context.pages) - 1 < pages[HOME].count("window.open"):
                    page.wait_for_timeout(50)
                for window in page.context.pages[1:]:
                    window.locator("#theirs:focus").wait_for()
                browser = PlaywrightBrowser(page, timeout=3.0)
                target = controls(browser.snapshot())[0]
                assert browser.probe(target, PROBE)
                error = None
                try:
                    browser.call("browser_type", {"target": target, "text": text})
                except BrowserError as raised:
                    error = str(raised)
                page.wait_for_timeout(50)
                theirs = [frame.locator("#theirs").input_value() for frame in [*page.frames[1:], *(window.main_frame for window in page.context.pages[1:])]]
                yield error, page.locator("#own").input_value(), theirs
                page.context.close()
            running.close()

    async def awaited():
        from playwright.async_api import async_playwright

        seen = []
        async with async_playwright() as playwright:
            chosen = getattr(playwright, answerer)
            if not os.path.exists(chosen.executable_path):
                pytest.skip(f"{answerer} is not installed")
            running = await chosen.launch()
            for pages, text in jobs:
                page = await running.new_page()

                async def serve(route):
                    await route.fulfill(content_type="text/html", body=pages.get(route.request.url, ""))

                await page.context.route("**/*", serve)
                await page.goto(HOME)
                while len(page.context.pages) - 1 < pages[HOME].count("window.open"):
                    await page.wait_for_timeout(50)
                for window in page.context.pages[1:]:
                    await window.locator("#theirs:focus").wait_for()
                browser = AsyncPlaywrightBrowser(page, timeout=3.0)
                target = controls(await browser.snapshot())[0]
                assert await browser.probe(target, PROBE)
                error = None
                try:
                    await browser.call("browser_type", {"target": target, "text": text})
                except BrowserError as raised:
                    error = str(raised)
                await page.wait_for_timeout(50)
                theirs = [await frame.locator("#theirs").input_value() for frame in [*page.frames[1:], *(window.main_frame for window in page.context.pages[1:])]]
                seen.append((error, await page.locator("#own").input_value(), theirs))
                await page.context.close()
            await running.close()
        return seen

    return asyncio.run(awaited()) if asynchronous else list(sync())


@pytest.mark.parametrize("answerer", ["chromium", "firefox", "webkit"])
@pytest.mark.parametrize("asynchronous", [False, True])
def test_a_text_stays_in_its_field_when_the_focus_is_moved(answerer, asynchronous):
    for how, (pages, tries) in MOVED.items():
        for error, own, theirs in on_pages(answerer, asynchronous, [(pages, "made-up")] * tries):
            assert theirs == [""] * (len(pages) - 1), how
            assert (error, own) == (None, "made-up"), how


@pytest.mark.parametrize("answerer", ["chromium", "firefox", "webkit"])
def test_a_text_arrives_in_every_kind_of_field_or_is_an_error(answerer):
    from playwright.sync_api import sync_playwright

    cases = json.loads(WRITES.read_text())
    assert len(cases) > 30
    wrong = []
    with sync_playwright() as playwright:
        chosen = getattr(playwright, answerer)
        if not os.path.exists(chosen.executable_path):
            pytest.skip(f"{answerer} is not installed")
        running = chosen.launch()
        for case in cases:
            page = running.new_page()
            page.set_content(case["page"])
            browser = PlaywrightBrowser(page, timeout=3.0)
            field = browser._looked_at["p"] = page.locator("#p").element_handle()
            error = None
            try:
                browser.call("browser_type", {"target": "p", "text": case["text"]})
            except BrowserError as raised:
                error = str(raised)
            case = {**case, **(case.get("in_webkit", {}) if answerer == "webkit" else {})}
            holds = field.evaluate("(p) => ['input', 'textarea'].includes(p.localName) ? p.value : p.textContent")
            other = page.evaluate("() => { const o = document.getElementById('o'); return o ? o.value : ''; }")
            # (A locked one is waited for first, and is an error of another name.)
            as_said = error is None if case["answer"] == "written" else error in (case["answer"], "Timeout exceeded.")
            if not as_said or (holds, other, field.get_attribute("title")) != (case["holds"], "", None):
                wrong.append((case["what"], error, holds, other))
            page.close()
        running.close()
    assert wrong == []


@pytest.mark.parametrize("answerer", ["chromium", "firefox", "webkit"])
@pytest.mark.parametrize("asynchronous", [False, True])
def test_a_look_holds_while_only_the_section_in_the_address_changes(answerer, asynchronous):
    """The address changes in the middle of the look itself, every time."""
    changes = {"#two": True, "/elsewhere": False}
    script = "() => { history.replaceState(null, '', '%s'); return 1; }"

    def sync():
        from playwright.sync_api import sync_playwright

        with sync_playwright() as playwright:
            chosen = getattr(playwright, answerer)
            if not os.path.exists(chosen.executable_path):
                pytest.skip(f"{answerer} is not installed")
            running = chosen.launch()
            for address in changes:
                page = running.new_page()
                page.route("**/*", lambda route: route.fulfill(content_type="text/html", body=FIELD))
                page.goto(HOME + "#one")
                browser = PlaywrightBrowser(page)
                yield browser.probe(controls(browser.snapshot())[0], script % address)
            running.close()

    async def awaited():
        from playwright.async_api import async_playwright

        async def serve(route):
            await route.fulfill(content_type="text/html", body=FIELD)

        seen = []
        async with async_playwright() as playwright:
            chosen = getattr(playwright, answerer)
            if not os.path.exists(chosen.executable_path):
                pytest.skip(f"{answerer} is not installed")
            running = await chosen.launch()
            for address in changes:
                page = await running.new_page()
                await page.route("**/*", serve)
                await page.goto(HOME + "#one")
                browser = AsyncPlaywrightBrowser(page)
                seen.append(await browser.probe(controls(await browser.snapshot())[0], script % address))
            await running.close()
        return seen

    seen = asyncio.run(awaited()) if asynchronous else list(sync())
    assert [look is not None for look in seen] == list(changes.values())
