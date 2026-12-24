# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright==1.66.1"]
# ///
"""Writes form-bodies.json: a form with a user name and a password as real browsers send it, by
each method and each way of writing the fields, with passwords that need writing.

    uv run page/tests/fixtures/form-bodies.py

It needs Playwright with its Chromium and Firefox. The page is made up here and served to the
browser by this script under an address that exists nowhere; nothing goes out. `src/leaving.rs`
reads it. Never edit the file by hand.
"""

import json
from pathlib import Path

from playwright.sync_api import sync_playwright

PAGE = "https://www.acme.example/signin"
PASSWORDS = ["R7#kq2!vLp9w", "a b+c%20d&e=f", 'ü"ß;\\/?@:', "--x\\r\\n' <&amp;>"]
WAYS = [("get", None), ("post", "application/x-www-form-urlencoded"), ("post", "multipart/form-data"), ("post", "text/plain")]


def main() -> None:
    out = []
    with sync_playwright() as playwright:
        for kind in (playwright.chromium, playwright.firefox):
            browser = kind.launch()
            for method, way in WAYS:
                for password in PASSWORDS:
                    page, sent = browser.new_page(), []
                    written = f' enctype="{way}"' if way else ""
                    body = f'<!doctype html><meta charset="utf-8"><form action="/session" method="{method}"{written}><input name="user"><input name="pass" type="password"><button>Sign in</button></form>'

                    def answer(route, body=None, *, page_body=body, sent=sent):
                        if route.request.url != PAGE:
                            sent.append(route.request)
                        route.fulfill(content_type="text/html", body=page_body if route.request.url == PAGE else "ok")

                    page.route("**/*", lambda route: answer(route))
                    page.goto(PAGE)
                    page.locator("[name=user]").fill("mayao")
                    page.locator("[name=pass]").fill(password)
                    page.locator("button").click()
                    page.wait_for_url("**/session*")
                    request = next(request for request in sent if "/session" in request.url)
                    raw = request.post_data_buffer
                    out.append({"browser": kind.name, "typed": password, "url": request.url, "kind": request.headers.get("content-type"), "body": list(raw) if raw is not None else None})
                    page.close()
            browser.close()
    path = Path(__file__).with_name("form-bodies.json")
    path.write_text("[\n" + ",\n".join(json.dumps(one) for one in out) + "\n]\n")
    print(f"{len(out)} requests in {path.name}")


if __name__ == "__main__":
    main()
