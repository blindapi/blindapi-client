"""The stretches of code the documentation shows, as functions the tests run.

A test runs every one of them against the local stack, with the
service's address and the made-up site's swapped for the local ones.
"""

import logging
import os
import urllib.error
import urllib.request
from typing import Optional

from playwright.sync_api import Page

from blindapi import BlindAPI, Vault
from blindapi.amber import Embedding
from blindapi.cascade import Label, Sorted, Taught
from blindapi.playwright import PlaywrightBrowser
from blindapi.scribe import Act, BrowserError, ScribeResult, ScribeTask, Step
from blindapi.tacet import Found


def logs() -> None:
    # Every stage as a line of the log, in place of what a terminal shows.
    logging.basicConfig(level=logging.INFO)


def fewer_logs() -> None:
    # Only this library's warnings, whatever the rest of the program logs.
    logging.getLogger("blindapi").setLevel(logging.WARNING)


def more_logs() -> None:
    # Every request as well, with its status and how long it took.
    logging.getLogger("blindapi").setLevel(logging.DEBUG)


def own_progress() -> BlindAPI:
    # A program that shows progress its own way hears each stage, logging or not.
    client = BlindAPI(
        "https://api.example",
        on_set_up=lambda progress: print(progress.describe()),
        on_session=lambda session: print(session.describe()),
    )
    return client


def sign_in() -> BlindAPI:
    client = BlindAPI("https://api.example")
    # The service gives an address and a code, which this shows. Open the address in a
    # browser, sign in there and allow the sign-in. No password is typed here.
    signed = client.sign_in()
    print("signed in as", signed.account)
    return client


def api_key() -> BlindAPI:
    # A key made in the app signs a program's calls. Keep it out of the code, like a password.
    client = BlindAPI("https://api.example", api_key=os.environ["BLINDAPI_API_KEY"])
    return client


def sign_in_shown(show) -> BlindAPI:
    client = BlindAPI("https://api.example")
    # A program with its own way of showing the address and the code is given them.
    client.sign_in(on_offer=show)
    return client


def set_up() -> BlindAPI:
    # This device keeps its secret key in ~/.blindapi. The key never leaves it.
    client = BlindAPI("https://api.example")
    # Once per device, and safe to run again: it carries on where it stopped. With
    # progress=True a terminal shows how far it is.
    client.device.set_up(models=["scribe"])
    return client


def saved_details(password: str) -> Vault:
    # The details a task may type.
    vault = Vault(
        {
            "name.full": "Maya Okafor",
            "email": "maya.okafor@example.com",
            "login.parcelly.email": "maya.okafor@example.com",
            "login.parcelly.password": password,
        },
        # A saved login is typed on its own site and nowhere else.
        sites={"parcelly": ["parcelly.example"]},
    )
    return vault


def start(client: BlindAPI, vault: Vault) -> ScribeTask:
    # A session is a machine that is ready for your requests. It closes by itself when idle.
    session = client.scribe.session()
    task = client.scribe.task("Sign in to my Parcelly account.", vault, session=session)
    return task


def fill(task: ScribeTask, page: Page) -> ScribeResult:
    # Runs the task on a Playwright page until it stops.
    result = task.run(PlaywrightBrowser(page))
    print(result.stop.reason)
    return result


def loop(task: ScribeTask, page: Page) -> Step:
    browser = PlaywrightBrowser(page)
    # A form that would take what was typed where it may not go is stopped as it leaves.
    with task.guard(browser):
        while True:
            # The page is encrypted here before it is sent, and the reply is opened here.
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
            task.browser_errors(failed)
    return step


def describe(step: Step) -> None:
    if isinstance(step, Act):
        # Calls to make in the browser. Each one was checked on this device first.
        for call in step.calls:
            print(call.tool, call.action)
        # What the device refused to do, and why.
        for refused in step.held_back:
            print("held back:", refused.action, "-", refused.why)
    else:
        # The task is over: "done" when the model says it is complete.
        print(step.reason)


class NoRedirects(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def own_transport() -> BlindAPI:
    http = urllib.request.build_opener(NoRedirects)

    # Sends one request and returns the answer, whatever its status.
    def send(method, url, headers, body, timeout_seconds):
        request = urllib.request.Request(url, data=body, method=method, headers=dict(headers))
        try:
            with http.open(request, timeout=timeout_seconds) as answer:
                return answer.status, list(answer.headers.items()), answer.read()
        except urllib.error.HTTPError as answer:
            return answer.code, list(answer.headers.items()), answer.read()

    client = BlindAPI("https://api.example", transport=send)
    return client


def text_set_up() -> BlindAPI:
    client = BlindAPI("https://api.example")
    # The keys for reading text are made here and sent once.
    client.device.set_up(models=["tacet"])
    return client


def find(client: BlindAPI, text: str) -> Found:
    # The text is encrypted here before it is sent, and the replies are opened here.
    found = client.tacet.find(
        text,
        on_progress=lambda progress: print(f"{progress.answered}/{progress.parts}"),
    )
    for span in found.spans:
        print(span.label, text[span.start : span.end])
    return found


def redact(found: Found) -> str:
    # Check that the whole text was read before trusting what was found in it.
    if not found.complete:
        for stretch in found.unchecked:
            print("not checked:", stretch.start, stretch.end)
    # Every finding is replaced by its kind, and anything unread by [unchecked].
    print(found.redacted)
    return found.redacted


def entities_set_up() -> BlindAPI:
    client = BlindAPI("https://api.example")
    # Heron reads text as Tacet does, and uses the same keys.
    client.device.set_up(models=["heron"])
    return client


def entities(client: BlindAPI, text: str) -> Found:
    # The text is encrypted here before it is sent, and the replies are opened here.
    found = client.heron.find(text)
    # Each span is an entity; its label is one of blindapi.heron.ENTITY_TYPES.
    for entity in found.spans:
        print(entity.label, text[entity.start : entity.end])
    # A stretch that could not be read may hold entities: it is listed, never left out.
    for stretch in found.unchecked:
        print("not checked:", stretch.start, stretch.end)
    return found


def labels_set_up() -> BlindAPI:
    client = BlindAPI("https://api.example")
    # Cascade has keys of its own. They are made here and sent once.
    client.device.set_up(models=["cascade"])
    return client


def teach(client: BlindAPI) -> Taught:
    # Your own labels: a sentence that describes each and, if you have them, examples.
    taught = client.cascade.teach(
        "support",
        [
            Label(
                "billing",
                "Questions about invoices, charges, refunds and payment methods.",
                ["I was charged twice for my subscription this month."],
            ),
            Label(
                "shipping",
                "Questions about delivery times, tracking numbers and lost parcels.",
                ["My parcel has been stuck in transit for a week."],
            ),
            Label(
                "account",
                "Questions about signing in, passwords and profile settings.",
                ["I forgot my password and the reset email never arrives."],
            ),
        ],
    )
    # The labels are kept on this device as "support". Check that they were.
    print(taught.kept, dict(zip(taught.labels, taught.taught)))
    return taught


def classify(client: BlindAPI, text: str) -> Optional[Sorted]:
    # The text is encrypted here before it is sent, and the reply is opened here.
    sorted_as = client.cascade.classify("support", text, most=3)
    if sorted_as is None:
        # The reply could not be used. Asking again gives the same answer.
        print("no label")
    else:
        # A label, and the next ones in order. No score comes back, by design.
        print(sorted_as.label, sorted_as.next)
    return sorted_as


def find_fast(client: BlindAPI, text: str) -> Found:
    # The fast one of the two models for this job, with the same calls. A session is with one
    # model: end the open one before turning to another.
    found = client.tacet.fast.find(text)
    print(found.redacted)
    return found


def embed(client: BlindAPI, text: str) -> Optional[Embedding]:
    # The text is encrypted here before it is sent, and the reply is opened here.
    embedding = client.amber.embed(text)
    if embedding is None:
        # The reply could not be used. Asking again gives the same answer.
        print("no embedding")
    else:
        # A list of numbers that says about as much as the text: keep it where you would
        # keep the text.
        print(len(embedding.vector), "numbers")
    return embedding
