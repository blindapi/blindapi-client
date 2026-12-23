import logging
import os

from playwright.sync_api import sync_playwright

from blindapi import BlindAPI, Vault
from blindapi.playwright import PlaywrightBrowser

# Show what the client is doing as it works. Without this line the library logs nothing.
logging.basicConfig(level=logging.INFO)

# This device is signed in already: `blindapi sign-in` in a terminal, or client.sign_in().
client = BlindAPI("https://api.example")
vault = Vault(
    {
        "login.parcelly.email": "maya.okafor@example.com",
        "login.parcelly.password": os.environ["PARCELLY_PASSWORD"],
    },
    sites={"parcelly": ["parcelly.example"]},
)

with sync_playwright() as playwright:
    browser = playwright.chromium.launch()
    page = browser.new_page()
    page.goto("https://parcelly.example/signin")
    result = client.scribe.run(
        PlaywrightBrowser(page), "Sign in to my Parcelly account.", vault
    )
    browser.close()

print(result.stop.reason)
for refused in result.held_back:
    print("held back:", refused.action, "-", refused.why)
