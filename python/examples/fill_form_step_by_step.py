import os

from playwright.sync_api import sync_playwright

from blindapi import BlindAPI, Vault
from blindapi.playwright import PlaywrightBrowser
from blindapi.scribe import Act, BrowserError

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
    chromium = playwright.chromium.launch()
    page = chromium.new_page()
    page.goto("https://parcelly.example/signin")
    browser = PlaywrightBrowser(page)
    task = client.scribe.task("Sign in to my Parcelly account.", vault)
    # A form that would take what was typed where it may not go is stopped as it leaves.
    with task.guard(browser):
        while True:
            # One step: the page is encrypted here and sent, and the reply is opened here.
            # Each control is looked at in the live page before anything is typed into it.
            step = task.step(browser.snapshot(), look=browser.probe)
            if not isinstance(step, Act):
                break
            failed = []
            for call in step.calls:
                # The button that sends the form is looked at once more, just before it is pressed.
                if call.look_again and task.press_refused(call, browser.probe):
                    continue
                try:
                    browser.call(call.tool, call.arguments)
                except BrowserError as error:
                    failed.append(f"{call.action}: {error}")
            # What the device refused to do stays undone, and says why.
            for refused in step.held_back:
                print("held back:", refused.action, "-", refused.why)
            task.browser_errors(failed)
    chromium.close()

# "done" when the model says the task is complete.
print(step.reason)
