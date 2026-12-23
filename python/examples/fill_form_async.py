import asyncio
import logging
import os

from playwright.async_api import async_playwright

from blindapi import AsyncBlindAPI, Vault
from blindapi.playwright import AsyncPlaywrightBrowser

# Show what the client is doing as it works. Without this line the library logs nothing.
logging.basicConfig(level=logging.INFO)


async def main() -> None:
    # This device is signed in already: `blindapi sign-in` in a terminal, or client.sign_in().
    client = AsyncBlindAPI("https://api.example")
    vault = Vault(
        {
            "login.parcelly.email": "maya.okafor@example.com",
            "login.parcelly.password": os.environ["PARCELLY_PASSWORD"],
        },
        sites={"parcelly": ["parcelly.example"]},
    )
    async with async_playwright() as playwright:
        browser = await playwright.chromium.launch()
        page = await browser.new_page()
        await page.goto("https://parcelly.example/signin")
        result = await client.scribe.run(
            AsyncPlaywrightBrowser(page), "Sign in to my Parcelly account.", vault
        )
        await browser.close()
    print(result.stop.reason)


asyncio.run(main())
