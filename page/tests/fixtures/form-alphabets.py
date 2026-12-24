# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright==1.66.1"]
# ///
"""Writes form-alphabets.json: a password as real browsers send it from a page that asks for an
old alphabet, or whose field has a `=` in its name, by each method and each way of writing the
fields.

    uv run page/tests/fixtures/form-alphabets.py

It needs Playwright with its Chromium and Firefox. The page is made up here and served to the
browser by this script under an address that exists nowhere; nothing goes out. `src/leaving.rs`
reads it. Never edit the file by hand.
"""

import json
from pathlib import Path

from playwright.sync_api import sync_playwright

PAGE = "https://www.acme.example/signin"
PASSWORDS = ["zürich 47", "5€ für Zoë", "пароль1", "パス1"]
ALPHABETS = ["windows-1252", "iso-8859-2", "koi8-r", "shift_jis", "gbk", "iso-2022-jp", "euc-jp", "euc-kr", "big5", "gb18030"]
FIELDS = [(password, alphabet, "pass") for password in PASSWORDS for alphabet in ALPHABETS] + [("R7#kq2!vLp9w", "utf-8", "pass=word")]
WAYS = [("get", None), ("post", "application/x-www-form-urlencoded"), ("post", "multipart/form-data"), ("post", "text/plain")]


def main() -> None:
    out = []
    with sync_playwright() as playwright:
        for kind in (playwright.chromium, playwright.firefox):
            browser = kind.launch()
            for method, way in WAYS:
                for password, alphabet, name in FIELDS:
                    page, sent = browser.new_page(), []
                    written = f' enctype="{way}"' if way else ""
                    body = f'<!doctype html><meta charset="utf-8"><form action="/session" method="{method}"{written} accept-charset="{alphabet}"><input name="{name}" type="password"><button>Sign in</button></form>'

                    def answer(route, *, page_body=body, sent=sent):
                        if route.request.url != PAGE:
                            sent.append(route.request)
                        route.fulfill(content_type="text/html", body=page_body if route.request.url == PAGE else "ok")

                    page.route("**/*", answer)
                    page.goto(PAGE)
                    page.locator("[type=password]").fill(password)
                    page.locator("button").click()
                    page.wait_for_url("**/session*")
                    request = next(request for request in sent if "/session" in request.url)
                    raw = request.post_data_buffer
                    out.append({"browser": kind.name, "typed": password, "alphabet": alphabet, "url": request.url, "kind": request.headers.get("content-type"), "body": list(raw) if raw is not None else None})
                    page.close()
            browser.close()
    path = Path(__file__).with_name("form-alphabets.json")
    path.write_text("[\n" + ",\n".join(json.dumps(one) for one in out) + "\n]\n")
    print(f"{len(out)} requests in {path.name}")


if __name__ == "__main__":
    main()
