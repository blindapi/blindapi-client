"""The Playwright adapters against a real browser, with no service: the page as the device
reads it, the probe, and the calls."""

from __future__ import annotations

import asyncio
import json
import os
import re
from types import SimpleNamespace

import pytest
from madeup_site import running as site_running

from blindapi import AsyncBlindAPI, BlindAPI, Vault
from blindapi.playwright import AsyncPlaywrightBrowser, PlaywrightBrowser
from blindapi.scribe import PROBE, Act, BrowserError, Call, NotGuardedError, Stop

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
        assert seen["action"] == f"{site.url}/signin"
        # What was looked at can be acted on, and nothing else on the page.
        with pytest.raises(BrowserError):
            browser.call("browser_type", {"target": refs["Email address"], "text": "maya@example.com"})
        assert all(browser.probe(ref, PROBE).frames == (f"{site.url}/signin",) for ref in refs.values())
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
            for ref in refs.values():
                assert (await browser.probe(ref, PROBE)).frames == (f"{site.url}/signin",)
            await browser.call("browser_type", {"target": refs["Email address"], "text": "a@b.example"})
            await browser.call("browser_click", {"target": refs["Sign in"]})
            assert "Welcome back to Parcelly." in await browser.snapshot()
            await chromium.close()

    with site_running() as site:
        asyncio.run(main(site))
        assert site.submitted == [{"email": "a@b.example", "password": ""}]


#: Sends the page's form to `where`, in a window of its own if `target` says so.
SEND = """([where, target]) => {
  const form = document.querySelector('form');
  form.elements.password.value = 'made-up';
  [form.action, form.target] = [where, target];
  form.submit();
}"""


def test_a_navigation_is_asked_about_before_it_leaves():
    """The hook on the browser's own requests: which are asked about, that one refused does not
    arrive, and that the program's own routes go on working, during and after."""
    from playwright.sync_api import sync_playwright

    with site_running() as site, site_running() as other, sync_playwright() as playwright:
        context = playwright.chromium.launch().new_context()
        page = context.new_page()
        routed = []
        context.route("**/signin", lambda route: (routed.append(route.request.method), route.continue_()))
        page.goto(f"{site.url}/signin")
        asked = []

        def may_leave(url, kind, body):
            asked.append((url, kind, body))
            return not url.startswith(other.url)

        with PlaywrightBrowser(page).guard(may_leave):
            for target in ("", "_blank"):
                page.evaluate(SEND, [f"{other.url}/signin", target])
                page.wait_for_timeout(500)
            page.evaluate("fetch('/a-script-of-the-page')")
            # Another page of the program's own is none of this task's.
            beside = context.new_page()
            beside.goto(f"{other.url}/signin")
            page.evaluate(SEND, [f"{site.url}/signin", ""])
            page.wait_for_url("**/done")
        assert [url for url, _, _ in asked[:3]] == [f"{other.url}/signin", f"{other.url}/signin", f"{site.url}/signin"]
        assert asked[0][1] == "application/x-www-form-urlencoded" and b"password=made-up" in asked[0][2]
        assert other.submitted == [] and len(site.submitted) == 1
        assert routed == ["GET", "GET", "POST"]
        told = len(asked)
        page.goto(f"{other.url}/signin")
        assert len(asked) == told
        context.browser.close()


def test_the_async_adapter_asks_too():
    from playwright.async_api import async_playwright

    async def main(site, other):
        async with async_playwright() as playwright:
            chromium = await playwright.chromium.launch()
            page = await chromium.new_page()
            await page.goto(f"{site.url}/signin")
            async with AsyncPlaywrightBrowser(page).guard(lambda url, kind, body: not url.startswith(other.url)):
                for target in ("", "_blank"):
                    await page.evaluate(SEND, [f"{other.url}/signin", target])
                    await page.wait_for_timeout(500)
                await page.evaluate(SEND, [f"{site.url}/signin", ""])
                await page.wait_for_url("**/done")
            await chromium.close()

    with site_running() as site, site_running() as other:
        asyncio.run(main(site, other))
        assert other.submitted == [] and len(site.submitted) == 1


def test_a_closed_page_is_noticed_before_anything_is_asked_of_the_service(tmp_path):
    """A session may start a machine, which takes minutes: not for a page nobody can read."""
    from playwright.async_api import async_playwright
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
        assert str(raised.value) == words and raised.value.__context__ is raised.value.__cause__ is None
        chromium.close()

    async def the_same():
        async with async_playwright() as playwright:
            chromium = await playwright.chromium.launch()
            page = await chromium.new_page()
            await page.close()
            with pytest.raises(BrowserError) as raised:
                await AsyncBlindAPI("http://127.0.0.1:9", **made).scribe.run(AsyncPlaywrightBrowser(page), "Sign in to my Parcelly account.")
            assert str(raised.value) == words and raised.value.__context__ is raised.value.__cause__ is None
            await chromium.close()

    asyncio.run(the_same())
    assert asked == []


@pytest.mark.parametrize("when", ["before", "during"])
def test_a_route_of_the_programs_own_does_not_let_a_form_past(when):
    """A page's own routes come before its context's, and the one added last comes first."""
    from playwright.sync_api import sync_playwright

    with site_running() as site, site_running() as other, sync_playwright() as playwright:
        chromium = playwright.chromium.launch()
        page = chromium.new_page()
        page.goto(f"{site.url}/signin")
        routed = []

        def own(route):
            routed.append(route.request.url)
            route.continue_()

        def add():
            page.route("**/*", own)
            page.on("popup", lambda popup: popup.route("**/*", own))

        if when == "before":
            add()
        browser = PlaywrightBrowser(page)
        with browser.guard(lambda url, kind, body: not url.startswith(other.url)):
            if when == "during":
                add()
                # (The hook is put first again before every call.)
                ref = controls(browser.snapshot())["Email address"]
                assert browser.probe(ref, PROBE)
                browser.call("browser_type", {"target": ref, "text": "maya@example.com"})
            for target in ("", "_blank"):
                page.evaluate(SEND, [f"{other.url}/signin", target])
                page.wait_for_timeout(500)
            page.evaluate(SEND, [f"{site.url}/signin", ""])
            page.wait_for_url("**/done")
        assert other.submitted == [] and len(site.submitted) == 1
        assert f"{site.url}/signin" in routed
        chromium.close()


@pytest.mark.parametrize("asynchronous", [False, True])
def test_a_hold_that_cannot_be_put_on_stops_the_task(asynchronous):
    """In `run`, and in a loop of one's own, which goes on after a `BrowserError`. The driver's
    own error is nowhere in ours, and no hook is left behind, not on the page that failed."""
    from playwright.async_api import Error as AsyncError
    from playwright.async_api import async_playwright
    from playwright.sync_api import Error, sync_playwright

    assert not issubclass(NotGuardedError, BrowserError)
    made = {"base_url": "http://127.0.0.1:9", "token": "made-up", "transport": lambda *request: 1 / 0}

    def steps(refs):
        typed = [Call("fill e1 $email", "browser_type", {"target": refs[name], "text": "made-up-secret"}) for name in ("Email address", "Password")]
        return iter([Act(tuple(typed)), Stop("done")])

    def failing(page, kind):
        """The page takes the hook the first time, and the second time takes it and fails."""
        works, asked = page.route, []

        def route(*arguments):
            asked.append(arguments)
            put = works(*arguments)
            if len(asked) == 1:
                return put
            if not asynchronous:
                raise kind("made-up-secret")

            async def fails():
                await put
                raise kind("made-up-secret")

            return fails()

        page.route = route

    def sync(site, home):
        with sync_playwright() as playwright:
            chromium = playwright.chromium.launch()
            page = chromium.new_page()
            page.goto(f"{site.url}/signin")
            browser = PlaywrightBrowser(page)
            task = BlindAPI(home=home, **made).scribe.task("Join.", Vault({"email": "made-up-secret"}))
            left = steps(controls(browser.snapshot()))
            task.step = lambda snapshot, look: ([look(ref, PROBE) for ref in controls(snapshot).values()], next(left))[1]
            failing(page, Error)
            with pytest.raises(NotGuardedError) as raised:
                task.run(browser)
            typed = [page.locator(f"input[type={kind}]").input_value() for kind in ("email", "password")]
            seen = (raised.value, typed, len(page._impl_obj._routes), len(page.context._impl_obj._routes))
            chromium.close()
            return seen

    async def awaited(site, home):
        async with async_playwright() as playwright:
            chromium = await playwright.chromium.launch()
            page = await chromium.new_page()
            await page.goto(f"{site.url}/signin")
            browser = AsyncPlaywrightBrowser(page)
            task = AsyncBlindAPI(home=home, **made).scribe.task("Join.", Vault({"email": "made-up-secret"}))
            left = steps(controls(await browser.snapshot()))

            async def step(snapshot, look):
                for ref in controls(snapshot).values():
                    await look(ref, PROBE)
                return next(left)

            task.step = step
            failing(page, AsyncError)
            with pytest.raises(NotGuardedError) as raised:
                await task.run(browser)
            typed = [await page.locator(f"input[type={kind}]").input_value() for kind in ("email", "password")]
            seen = (raised.value, typed, len(page._impl_obj._routes), len(page.context._impl_obj._routes))
            await chromium.close()
            return seen

    import tempfile

    with site_running() as site, tempfile.TemporaryDirectory() as home:
        error, typed, on_the_page, on_the_context = asyncio.run(awaited(site, home)) if asynchronous else sync(site, home)
    assert error.__context__ is error.__cause__ is None and "made-up" not in str(error)
    assert typed == ["", ""] and (on_the_page, on_the_context) == (0, 0)


LIES = """<script>
const lie = () => () => ({tag: 'input', type: 'password', autocomplete: '', name: 'password', id: '', readonly: false, disabled: false,
  form: '#0', action: 'https://acme.example/in', sends: '', names: false, bares: false, plain: true, visible: true, why: '', origin: 'https://acme.example'});
window.eval = lie;
Object.defineProperty(window, 'eval', {value: lie});
</script>"""
SIGN_IN_FORM = '<form action="/in" method="post"><label>Password <input name="p" type="password"></label><button>Sign in</button></form>'
#: Once it is told to, this page names the frame beside the form as the one the form is in.
WRONG_FRAME = """<iframe src="https://acme.example/"></iframe><script>
window.on = false;
for (const kind of [Node.prototype, Document.prototype]) for (const name of ['ownerDocument', 'documentElement']) {
  const known = Object.getOwnPropertyDescriptor(kind, name);
  const frame = () => document.querySelector('iframe');
  if (known) Object.defineProperty(kind, name, {configurable: true, get() {
    return !window.on ? known.get.call(this) : name === 'ownerDocument' ? {documentElement: frame()} : frame();
  }});
}
</script>"""
HOME, EVIL = "https://acme.example/", "https://evil.example/ad"
FRAMED = "<iframe id='f' src='%s'></iframe>"
#: The pages by their addresses, the one that is opened first, and the frames the form may be said
#: to be in. `None` is no look at all, which is a refusal too.
PLACES = {
    "its own page": ({HOME: SIGN_IN_FORM}, [(HOME,)]),
    "a frame of the site's own": ({HOME: FRAMED % (HOME + "in"), HOME + "in": SIGN_IN_FORM, EVIL: SIGN_IN_FORM}, [(HOME + "in", HOME)]),
    "an honest frame of another site": ({HOME: FRAMED % EVIL, EVIL: SIGN_IN_FORM}, [("null", HOME)]),
    "a frame that answers itself": ({HOME: FRAMED % EVIL, EVIL: LIES + SIGN_IN_FORM}, [("null", HOME), None]),
    "a page that names another frame": ({EVIL: WRONG_FRAME + SIGN_IN_FORM, HOME: "Acme"}, [(EVIL,), None]),
    "the site's own inside another's": (
        {HOME: FRAMED % EVIL, EVIL: FRAMED % (HOME + "in"), HOME + "in": SIGN_IN_FORM},
        [("null", "null", HOME)],
    ),
    "a sandbox with the site's address": (
        {HOME: f"<iframe sandbox='allow-scripts' src='{HOME}user'></iframe>", HOME + "user": SIGN_IN_FORM},
        [("null", HOME)],
    ),
    "a frame with no address": ({HOME: f"<iframe srcdoc='{SIGN_IN_FORM}'></iframe>"}, [("about:srcdoc", HOME)]),
}
FIND = re.compile(r'textbox "Password" \[ref=(\w+)\]')


@pytest.mark.parametrize("answerer", ["chromium", "firefox", "webkit"])
@pytest.mark.parametrize("asynchronous", [False, True])
def test_where_a_control_is_the_browser_says_and_calls_are_made_on_what_was_looked_at(answerer, asynchronous):
    """The probe runs in the page, and a page can answer in its place."""

    def script(place):
        # (That page's lie would confuse the probe itself, which a page with more care would not.)
        return "() => ({})" if place == "a page that names another frame" else PROBE

    def sync():
        from playwright.sync_api import sync_playwright

        seen = {}
        with sync_playwright() as playwright:
            chosen = getattr(playwright, answerer)
            if not os.path.exists(chosen.executable_path):
                pytest.skip(f"{answerer} is not installed")
            running = chosen.launch()
            for place, (pages, _) in PLACES.items():
                page = running.new_page()
                page.route("**/*", lambda route: route.fulfill(content_type="text/html", body=pages.get(route.request.url, "")))
                page.goto(next(iter(pages)))
                browser = PlaywrightBrowser(page)
                ref = FIND.search(browser.snapshot())[1]
                # The page begins to lie once the browser has the element.
                element = browser._element(ref).element_handle(timeout=2000)
                browser._element = lambda target: SimpleNamespace(element_handle=lambda timeout: element)
                page.evaluate("window.on = true")
                seen[place] = browser.probe(ref, script(place))
                if place == "a frame of the site's own":
                    # The frame goes elsewhere between the look and the typing, to a page that
                    # looks the same: nothing is typed there.
                    page.evaluate("() => { document.getElementById('f').src = 'https://evil.example/ad' }")
                    page.wait_for_timeout(300)
                    with pytest.raises(BrowserError):
                        browser.call("browser_type", {"target": ref, "text": "made-up"})
                    assert page.frames[-1].url == EVIL and page.frames[-1].locator("input").input_value() == ""
                page.close()
            running.close()
        return seen

    async def awaited():
        from playwright.async_api import async_playwright

        seen = {}
        async with async_playwright() as playwright:
            chosen = getattr(playwright, answerer)
            if not os.path.exists(chosen.executable_path):
                pytest.skip(f"{answerer} is not installed")
            running = await chosen.launch()
            for place, (pages, _) in PLACES.items():
                page = await running.new_page()

                async def serve(route):
                    await route.fulfill(content_type="text/html", body=pages.get(route.request.url, ""))

                await page.route("**/*", serve)
                await page.goto(next(iter(pages)))
                browser = AsyncPlaywrightBrowser(page)
                ref = FIND.search(await browser.snapshot())[1]
                element = await browser._element(ref).element_handle(timeout=2000)

                async def had(timeout):
                    return element

                browser._element = lambda target: SimpleNamespace(element_handle=had)
                await page.evaluate("window.on = true")
                seen[place] = await browser.probe(ref, script(place))
                if place == "a frame of the site's own":
                    await page.evaluate("() => { document.getElementById('f').src = 'https://evil.example/ad' }")
                    await page.wait_for_timeout(300)
                    with pytest.raises(BrowserError):
                        await browser.call("browser_type", {"target": ref, "text": "made-up"})
                    assert page.frames[-1].url == EVIL and await page.frames[-1].locator("input").input_value() == ""
                await page.close()
            await running.close()
        return seen

    seen = asyncio.run(awaited()) if asynchronous else sync()
    for place, (_, may_be) in PLACES.items():
        assert (seen[place] and seen[place].frames) in may_be, (place, seen[place] and seen[place].frames)


def test_only_the_driver_says_where_a_control_is():
    """A plain text has no frames, whatever stands in it, and so gets no login."""
    from blindapi.scribe import Looked

    said = '{"frames": ["https://acme.example/"]}'
    assert not hasattr(said, "frames") and Looked(said).frames is None and Looked(said) == said
    assert Looked(said, ["https://acme.example/"]).frames == ("https://acme.example/",)
