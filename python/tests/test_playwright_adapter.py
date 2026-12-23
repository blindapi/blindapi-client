"""The Playwright adapters against a real browser, with no service: the page as the device
reads it, the probe, and the calls."""

from __future__ import annotations

import asyncio
import json
import re

import pytest
from madeup_site import running as site_running

from blindapi import AsyncBlindAPI, BlindAPI
from blindapi.playwright import AsyncPlaywrightBrowser, PlaywrightBrowser
from blindapi.scribe import PROBE, BrowserError

SNAPSHOT = re.compile(
    r"\A### Page\n- Page URL: http://127\.0\.0\.1:\d+/signin\n"
    r"- Page Title: Sign in to Parcelly · Parcelly\n### Snapshot\n```yaml\n(?P<tree>.*)\n```\Z",
    re.DOTALL,
)


def controls(snapshot: str) -> dict[str, str]:
    """The browser's reference for each control, by its name."""
    found = re.findall(r'- (?:textbox|button) "([^"]+)" \[ref=(\w+)\]', snapshot)
    return dict(found)


def test_a_page_is_read_looked_at_and_acted_on():
    from playwright.sync_api import sync_playwright

    with site_running() as site, sync_playwright() as playwright:
        chromium = playwright.chromium.launch()
        page = chromium.new_page()
        page.goto(f"{site.url}/signin")
        browser = PlaywrightBrowser(page, timeout=1)
        snapshot = browser.snapshot()
        assert SNAPSHOT.match(snapshot), snapshot
        refs = controls(snapshot)
        assert list(refs) == ["Email address", "Password", "Sign in"]

        seen = json.loads(browser.probe(refs["Password"], PROBE))
        assert (seen["tag"], seen["type"], seen["visible"]) == ("input", "password", True)
        assert seen["action"] == f"{site.url}/signin" and seen["origin"] == site.url
        # What cannot be reached has not been looked at, and cannot be acted on.
        assert browser.probe("e999", PROBE) is None
        with pytest.raises(BrowserError):
            browser.call("browser_click", {"target": "e999"})
        with pytest.raises(BrowserError):
            browser.call("browser_drag", {"target": refs["Sign in"]})

        browser.call("browser_type", {"target": refs["Email address"], "text": "maya@example.com"})
        browser.call("browser_type", {"target": refs["Password"], "text": "made-up"})
        browser.call("browser_click", {"target": refs["Sign in"]})
        assert "Welcome back to Parcelly." in browser.snapshot()
        assert site.submitted == [{"email": "maya@example.com", "password": "made-up"}]
        chromium.close()


def test_the_async_adapter_does_the_same():
    from playwright.async_api import async_playwright

    async def main(site):
        async with async_playwright() as playwright:
            chromium = await playwright.chromium.launch()
            page = await chromium.new_page()
            await page.goto(f"{site.url}/signin")
            browser = AsyncPlaywrightBrowser(page, timeout=1)
            snapshot = await browser.snapshot()
            assert SNAPSHOT.match(snapshot), snapshot
            refs = controls(snapshot)
            seen = json.loads(await browser.probe(refs["Email address"], PROBE))
            assert (seen["type"], seen["name"], seen["form"]) == ("email", "email", "#0")
            assert await browser.probe("e999", PROBE) is None
            with pytest.raises(BrowserError):
                await browser.call("browser_click", {"target": "e999"})
            await browser.call("browser_type", {"target": refs["Email address"], "text": "a@b.example"})
            await browser.call("browser_click", {"target": refs["Sign in"]})
            assert "Welcome back to Parcelly." in await browser.snapshot()
            await chromium.close()

    with site_running() as site:
        asyncio.run(main(site))
        assert site.submitted == [{"email": "a@b.example", "password": ""}]


def test_a_closed_page_is_noticed_before_anything_is_asked_of_the_service(tmp_path):
    """A session may start a machine, which takes minutes: not for a page nobody can read."""
    from playwright.async_api import Error as AsyncError
    from playwright.async_api import async_playwright
    from playwright.sync_api import Error as SyncError
    from playwright.sync_api import sync_playwright

    asked = []

    def service(*request):
        asked.append(request)
        raise ConnectionError("nothing is to be asked")

    words = "The browser page is closed or can't be read. Open a page and run again. No machine was started."
    made = {"token": "made-up", "home": tmp_path, "transport": service}
    with sync_playwright() as playwright:
        chromium = playwright.chromium.launch()
        page = chromium.new_page()
        page.close()
        with pytest.raises(BrowserError) as raised:
            BlindAPI("http://127.0.0.1:9", **made).scribe.run(PlaywrightBrowser(page), "Sign in to my Parcelly account.")
        assert str(raised.value) == words and isinstance(raised.value.__cause__, SyncError)
        chromium.close()

    async def the_same():
        async with async_playwright() as playwright:
            chromium = await playwright.chromium.launch()
            page = await chromium.new_page()
            await page.close()
            with pytest.raises(BrowserError) as raised:
                await AsyncBlindAPI("http://127.0.0.1:9", **made).scribe.run(AsyncPlaywrightBrowser(page), "Sign in to my Parcelly account.")
            assert str(raised.value) == words and isinstance(raised.value.__cause__, AsyncError)
            await chromium.close()

    asyncio.run(the_same())
    assert asked == []
