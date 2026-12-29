"""The package around the extension module, with no service behind it: what it refuses,
what it raises, and what it never shows."""

from __future__ import annotations

import asyncio
import json
import stat
import subprocess
import sys

import pytest

import blindapi
from blindapi import (
    _native,
    AsyncBlindAPI,
    BlindAPI,
    CapacityError,
    KeyRetiredError,
    NotFoundError,
    NotSetUpError,
    NotSignedInError,
    ProtocolError,
    RefusedError,
    ReleaseError,
    ServerError,
    SetupProgress,
    UnusableError,
    Vault,
)
from blindapi.scribe import PROBE, Act, BrowserError, Call, HeldBack, NotGuardedError, Stop, _step

# Made up: no service gave this out.
TOKEN = "a-made-up-token-4f1c9a"


class Canned:
    """A transport that answers every request the same way and notes what it was asked."""

    def __init__(self, status: int = 200, body: object = None):
        self.status = status
        self.body = json.dumps(body if body is not None else {}).encode()
        self.asked: list[tuple[str, str, dict]] = []

    def __call__(self, method, url, headers, body, timeout_seconds):
        self.asked.append((method, url, dict(headers)))
        return self.status, [("Content-Type", "application/json")], self.body


def test_a_vault_refuses_what_it_cannot_hold_and_shows_no_value():
    vault = Vault({"email": "maya.okafor@example.com", "card.number": "4242424242424242"})
    assert vault.keys() == ["email", "card.number"] and len(vault) == 2
    assert repr(vault) == "Vault(2 entries)" == str(vault)
    for values in ({"a=b": "x"}, {"": "x"}, [("email", "a"), ("email", "b")]):
        with pytest.raises(ValueError):
            Vault(values)
    with pytest.raises(ValueError) as refused:
        Vault({"card.number": "4242 4242\n4242 4242"})
    # The words name the key and never the value.
    assert "card.number" in str(refused.value) and "4242" not in str(refused.value)


def test_a_client_needs_an_address_and_takes_plain_http_for_this_machine_only(
    tmp_path, monkeypatch
):
    monkeypatch.delenv("BLINDAPI_BASE_URL", raising=False)
    monkeypatch.delenv("BLINDAPI_TOKEN", raising=False)
    with pytest.raises(ValueError):
        BlindAPI(home=tmp_path)
    with pytest.raises(UnusableError):
        BlindAPI("http://service.example", home=tmp_path)
    assert not BlindAPI("https://service.example/", home=tmp_path).signed_in
    monkeypatch.setenv("BLINDAPI_BASE_URL", "http://127.0.0.1:9")
    monkeypatch.setenv("BLINDAPI_TOKEN", TOKEN)
    monkeypatch.setenv("BLINDAPI_HOME", str(tmp_path / "from-the-environment"))
    client = BlindAPI()
    assert client.base_url == "http://127.0.0.1:9" and client.token == TOKEN
    # The folder is made at once, for its owner alone.
    home = tmp_path / "from-the-environment"
    assert client.device.home == home and stat.S_IMODE(home.stat().st_mode) == 0o700


def test_the_token_is_in_no_repr_and_goes_only_where_it_signs(tmp_path):
    canned = Canned(body={"totals": {"pages": 0, "ciphertexts": 0, "compute_seconds": 0.0}, "pages": []})
    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=canned)
    usage = client.usage()
    assert usage.totals.pages == 0 and usage.pages == ()
    method, url, headers = canned.asked[0]
    assert (method, url) == ("GET", "http://127.0.0.1:9/api/blindapi/usage/")
    assert headers["Authorization"] == f"Bearer {TOKEN}"
    shown = [repr(client), str(client), repr(client.device), repr(client.scribe)]
    shown += [repr(client.scribe.task("Sign in.", Vault({"login.acme.password": "hunter2-hunter2"})))]
    assert not any(TOKEN in text or "hunter2" in text for text in shown)
    assert repr(client) == "BlindAPI('http://127.0.0.1:9', signed in)"


@pytest.mark.parametrize(
    ("status", "body", "raised"),
    [
        (400, {"code": "no_bundle", "detail": "Send this device's keys first."}, RefusedError),
        (401, {"code": "not_signed_in", "detail": ""}, NotSignedInError),
        (404, {"code": "no_session", "detail": ""}, NotFoundError),
        (500, {"detail": "oops"}, ProtocolError),
        (200, "not what the protocol describes", ProtocolError),
    ],
)
def test_what_the_service_refuses_is_raised_by_kind(tmp_path, status, body, raised):
    client = BlindAPI(
        "http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=Canned(status, body)
    )
    with pytest.raises(raised) as refusal:
        client.usage()
    assert isinstance(refusal.value, blindapi.BlindAPIError)
    assert TOKEN not in str(refusal.value)
    if raised is RefusedError:
        # The code is what a program reads; the words are for a person.
        assert refusal.value.code == "no_bundle"
        assert refusal.value.detail == "Send this device's keys first."


def test_what_a_transport_or_a_callback_raises_is_what_the_caller_gets(tmp_path):
    class Unplugged(Exception):
        pass

    def unplugged(*request):
        raise Unplugged()

    client = holding(BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=unplugged))
    with pytest.raises(Unplugged):
        client.usage()
    # And the client is as good as before.
    with pytest.raises(Unplugged):
        client.sessions.current()


@pytest.mark.parametrize("transport", ["None", "lambda *request: 1 / 0"])
def test_a_program_that_ends_with_the_service_out_of_reach_shows_no_traceback(tmp_path, transport):
    program = (
        "import logging, sys, types; from blindapi import BlindAPI\n"
        "logging.basicConfig(level=logging.WARNING)\n"
        "client = BlindAPI('http://127.0.0.1:9', token='made-up', home=sys.argv[1], transport=" + transport + ")\n"
        "[device._hold_bundle_for_tests('" + HELD + "') for device in client._models.values()]\n"
        "client.sessions._opened = types.SimpleNamespace(id='made-up')\n"
    )
    ran = subprocess.run([sys.executable, "-W", "ignore", "-c", program, str(tmp_path)], capture_output=True, text=True)
    assert ran.returncode == 0 and "Traceback" not in ran.stderr
    assert ran.stderr.startswith("WARNING:blindapi.session:the session was not ended with the program (")
    assert ran.stderr.count("\n") == 1, ran.stderr



def test_nothing_is_made_or_kept_before_an_account_and_a_set_up(tmp_path):
    canned = Canned()
    client = BlindAPI("http://127.0.0.1:9", home=tmp_path, transport=canned)
    with pytest.raises(NotSignedInError):
        client.device.set_up()
    assert canned.asked == [] and list(tmp_path.iterdir()) == []
    with pytest.raises(NotSetUpError):
        client.scribe.release


def test_a_step_reads_as_calls_or_a_stop_and_shows_no_value():
    act = _step(
        json.dumps(
            {
                "calls": [
                    {
                        "action": "fill e2 $login.acme.password",
                        "tool": "browser_type",
                        "arguments": {"target": "e12", "text": "hunter2-hunter2"},
                    }
                ],
                "refused": [{"action": "click e9", "why": "the button shows the password"}],
            }
        )
    )
    assert isinstance(act, Act) and act.calls[0].arguments["text"] == "hunter2-hunter2"
    assert act.held_back == (HeldBack("click e9", "the button shows the password"),)
    assert "hunter2" not in repr(act) and "browser_type" in repr(act)
    assert act.calls[0] == Call("fill e2 $login.acme.password", "browser_type", act.calls[0].arguments)
    assert _step('{"stop": "done"}') == Stop("done") and Stop("done").done
    # A task that says not to send the form: what was left is said, and it is not done.
    unsent = _step('{"stop": "not_sent", "refused": [{"action": "click e2", "why": "the form is not to be sent"}]}')
    assert unsent == Stop("not_sent", (HeldBack("click e2", "the form is not to be sent"),)) and not unsent.done
    stuck = _step('{"stop": "stuck", "refused": [{"action": "fill e1 $email", "why": "w"}]}')
    assert stuck == Stop("stuck", (HeldBack("fill e1 $email", "w"),)) and not stuck.done


SECRET = "Tr0ub4dor&3"


class Failing:
    """A browser of the caller's own, whose driver repeats in its errors what it was to type:
    when it is to type it, when it reads the page after it, or when it is to hold the requests."""

    def __init__(self, where: str, kind: type[Exception]):
        self.where, self.kind, self.filled = where, kind, False

    def fails(self, where: str) -> None:
        if self.where == where:
            try:
                raise ValueError(f"inside: {SECRET}")
            except ValueError as inner:
                raise self.kind(f"no field for {SECRET}\nCall log: {SECRET}") from inner

    def snapshot(self) -> str:
        if self.filled:
            self.fails("snapshot")
        return "### Page"

    def probe(self, target, script):
        self.fails("probe")

    def call(self, tool, arguments):
        self.filled = True
        self.fails("call")

    def guard(self, may_leave):
        import contextlib

        self.fails("guard")
        return contextlib.nullcontext()


class FailingAsync(Failing):
    async def snapshot(self):
        return Failing.snapshot(self)

    async def probe(self, target, script):
        return Failing.probe(self, target, script)

    async def call(self, tool, arguments):
        return Failing.call(self, tool, arguments)


def of_an_error(error: BaseException) -> str:
    """All there is of an error: its traceback, its text, and the same of its cause and of what
    it came up in, hidden or not."""
    import traceback

    said, waiting = "", [error]
    while waiting:
        one = waiting.pop()
        said += "".join(traceback.format_exception(type(one), one, one.__traceback__)) + repr(one.args) + repr(vars(one))
        waiting += [other for other in (one.__cause__, one.__context__) if other is not None]
    return said


@pytest.mark.parametrize("asynchronous", [False, True])
@pytest.mark.parametrize("kind", [RuntimeError, BrowserError])
def test_the_browser_drivers_own_words_go_nowhere(tmp_path, kind, asynchronous):
    vault = Vault({"login.acme.password": SECRET}, sites={"acme": ["acme.example"]})
    steps = [Act((Call("fill e1 $login.acme.password", "browser_type", {"target": "e1", "text": SECRET}),)), Stop("done")]

    def run(where):
        made = {"token": TOKEN, "home": tmp_path, "transport": Canned()}
        if not asynchronous:
            task = BlindAPI("http://127.0.0.1:9", **made).scribe.task("Sign in to my Acme account.", vault)
            left = iter(steps)
            task.step = lambda snapshot, look: (where == "probe" and look("e1", PROBE), next(left))[1]
            return task.run(Failing(where, kind))
        task = AsyncBlindAPI("http://127.0.0.1:9", **made).scribe.task("Sign in to my Acme account.", vault)
        left = iter(steps)

        async def step(snapshot, look):
            if where == "probe":
                await look("e1", PROBE)
            return next(left)

        task.step = step
        return asyncio.run(task.run(FailingAsync(where, kind)))

    # What could not be typed is told in the library's words, and the task goes on.
    result = run("call")
    assert result.done and len(result.browser_errors) == 1 and SECRET not in repr(result), result
    # A page that cannot be read, or a hold that cannot be put on, stops it.
    for where in ("snapshot", "guard", "probe"):
        with pytest.raises(NotGuardedError if where == "guard" else BrowserError) as raised:
            run(where)
        assert SECRET not in of_an_error(raised.value), where


def test_a_task_says_what_its_wording_allows(tmp_path):
    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=Canned())
    assert client.scribe.task("Sign in to my Acme account.").allowed == ("login",)
    assert client.scribe.task("Do the thing.").allowed == ()
    allowed = client.scribe.task("Do the thing.", allow=["card", "address"]).allowed
    assert allowed == ("card", "address")
    # No wording gives leave to use the card: the program does.
    assert "card" not in client.scribe.task("Buy the blue jacket with my saved card.").allowed
    with pytest.raises(ValueError):
        client.scribe.task("Do the thing.", allow=["everything"])
    task = client.scribe.task("Sign in to my Acme account.")
    assert task.stopped is None and task.pages_sent == 0 and task.said is None
    assert repr(task) == "ScribeTask(running, 0 pages sent)"


def test_progress_reads_as_a_line_for_a_person():
    # The line is the library's own sentence, handed over with the progress it is for; the
    # package words none of its own.
    line = "one-time set-up: sent 67.1 MB of 2458.0 MB"
    progress = SetupProgress("uploading", None, 64 << 20, 2458 * 10**6, line)
    assert progress.describe() == progress.line == line


def test_the_probe_is_a_function_of_one_element():
    assert PROBE.lstrip().startswith("(el) =>")


def test_the_asyncio_client_is_the_same_client(tmp_path):
    canned = Canned(
        body={"totals": {"pages": 2, "ciphertexts": 4, "streams": 6, "compute_seconds": 1.5}, "pages": []}
    )

    async def main():
        client = AsyncBlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=canned)
        usage, again = await asyncio.gather(client.usage(), client.usage())
        assert usage == again and usage.totals.compute_seconds == 1.5 and usage.totals.streams == 6
        assert TOKEN not in repr(client) and repr(client).startswith("AsyncBlindAPI(")
        with pytest.raises(NotSetUpError):
            client.scribe.release
        return client.scribe.task("Sign in to my Acme account.").allowed

    assert asyncio.run(main()) == ("login",)
    assert len(canned.asked) == 2


def test_a_text_result_with_a_stretch_unchecked_is_never_clean():
    from blindapi.heron import Found, Span, Unchecked

    said = {"spans": [], "unchecked": [{"start": 0, "end": 40}], "complete": False}
    found = Found._from_json(json.dumps({**said, "redacted": "[unchecked] and more", "parts": 3}))
    # Nothing was found, and that is not the same as nothing being there.
    assert found.spans == () and not found.clean and not found.complete
    assert found.unchecked == (Unchecked(0, 40),)
    whole = Found._from_json(
        json.dumps(
            {
                "spans": [{"start": 0, "end": 6, "label": "person"}],
                "unchecked": [],
                "complete": True,
                "redacted": "[person] left",
                "parts": 1,
            }
        )
    )
    assert whole.spans == (Span(0, 6, "person"),) and whole.complete and not whole.clean
    # The one class serves both models that read a text.
    from blindapi import tacet

    assert tacet.Found is Found and tacet.Span is Span


def test_heron_is_a_namespace_with_the_entity_types_of_its_model(tmp_path):
    from blindapi.heron import ENTITY_TYPES

    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=Canned())
    assert (client.heron.model, client.tacet.model, client.scribe.model) == (
        "heron",
        "tacet",
        "scribe",
    )
    assert repr(client.heron) == "Heron()"
    with pytest.raises(NotSetUpError):
        client.heron.release
    # The types the library names are the ones the model's own file has.
    from conftest import CLIENT

    file = (CLIENT / "text/tests/fixtures/heron-both-ways/client-model.bin").read_bytes()
    header = json.loads(file[12 : 12 + int.from_bytes(file[8:12], "little")])
    kinds = sorted({label[2:] for label in header["labels"] if label != "O"})
    assert tuple(kinds) == ENTITY_TYPES and len(header["labels"]) == 17
    assert int.from_bytes(file[4:8], "little") == 2 and header["layout"]["both_ways"]

    async def main():
        aclient = AsyncBlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=Canned())
        with pytest.raises(NotSetUpError):
            aclient.heron.release

    asyncio.run(main())


def test_the_rest_of_the_keys_goes_on_a_thread_and_what_stops_it_is_kept(tmp_path):
    client = BlindAPI(
        "http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=Canned()
    )
    # Nothing is set up here, so there is nothing to send: the thread ends with that, and
    # whoever waits for it hears it.
    upload = client.device.send_rest(wait=False)
    with pytest.raises(NotSetUpError):
        upload.wait(30)
    assert upload.done and upload.outcome is None and "failed" in repr(upload)
    assert client.device.rest is upload
    with pytest.raises(NotSetUpError):
        client.device.send_rest()
    # Stopping one that is over is nothing.
    upload.stop()
    # Nobody is signed in: no thread's work is begun for nobody.
    nobody = BlindAPI("http://127.0.0.1:9", home=tmp_path / "other", transport=Canned())
    with pytest.raises(NotSignedInError):
        nobody.device.send_rest()


def test_a_service_that_lies_about_a_models_class_of_key_gets_no_keys(tmp_path):
    # One secret key for a class of model, and the class is the library's to say. A release
    # for the text model that says its keys are the form model's class would have texts
    # sent under the key that guards pages: refused before anything is fetched or made.
    link = {"method": "GET", "url": "http://127.0.0.1:9/a-link", "headers": {}, "expires_at": "2030-01-01T00:00:00Z"}
    file = {"sha256": "ab" * 32, "size": 100, "download": link}
    release = {
        "name": "tacet-1",
        "model": "tacet",
        "class": "actions",
        "chain": "ab" * 32,
        "params": file,
        "client_model": file,
        "ciphertext_bytes": None,
        "limits": {"bundle_bytes": 1 << 30, "page_ciphertexts": 8, "page_bytes": 1 << 28, "wait_seconds": 25},
    }
    service = Canned(body=release)
    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=service)
    with pytest.raises(ReleaseError) as refused:
        client.device.set_up(models=["tacet"], rest="later")
    assert "`actions`" in str(refused.value) and "`spans`" in str(refused.value)
    # The same release under the form model's name is not the model that was asked for.
    service.body = json.dumps({**release, "class": "spans"}).encode()
    with pytest.raises(ReleaseError) as refused:
        client.device.set_up(models=["scribe"], rest="later")
    assert "not the model that was asked for" in str(refused.value)
    # Nothing was fetched, made or kept: no key of any class.
    assert not [kept.name for kept in tmp_path.iterdir() if kept.name.startswith("secret-")]
    assert all("a-link" not in url for _, url, _ in service.asked)


def test_a_retired_key_is_a_device_to_set_up_again():
    # What a caller sees when this device stopped using its secret key in the middle of a
    # request (too many replies under it failed the device's checks, or its budget of
    # requests is spent): an error that is a NotSetUpError, since the device has to have a
    # new key first, which the next request sees to, and progress that says why.
    assert issubclass(KeyRetiredError, NotSetUpError)
    assert issubclass(KeyRetiredError, blindapi.BlindAPIError)
    said = "this device's secret key was retired: 3 replies under it did not pass this device's checks. The next request renews it first"
    assert SetupProgress("key_retired", said, line=said).describe() == said



# A session that is ready, as the service words one: what a canned transport answers so a
# call gets as far as the device.
# The bundle a stand-in test's device takes for its own: a session is this device's only where
# it names the device's own bundle, and these tests make none (`_hold_bundle_for_tests`, in
# the build for tests alone).
HELD = "a-made-up-bundle-of-this-device"


def holding(client: BlindAPI) -> BlindAPI:
    """`client`, whose device of every model takes `HELD` for its own bundle."""
    for device in client._models.values():
        device._hold_bundle_for_tests(HELD)
    return client


READY = {
    "id": "a-made-up-session",
    "state": "ready",
    "revision": 5,
    "reason": "",
    "estimate": None,
    "created_at": "2026-01-01T00:00:00Z",
    "ready_at": None,
    "idle_ends_at": None,
    "ended_at": None,
}


def test_cascade_takes_labels_and_gives_labels_and_nothing_of_a_vector(tmp_path):
    import dataclasses

    from blindapi import _native, cascade
    from blindapi.cascade import Cascade, Label, Sorted, Taught

    # What the calls return, field for field: words, counts and flags. A field added here
    # is a change to this test; a score or a vector is never one of them.
    assert [f.name for f in dataclasses.fields(Sorted)] == ["label", "next", "cut_short"]
    assert [f.name for f in dataclasses.fields(Taught)] == [
        "labels",
        "taught",
        "dropped",
        "texts_cut_short",
        "kept",
    ]
    assert set(cascade.__all__) == {"Cascade", "Label", "Sorted", "Taught", "TextProgress"}
    # What the namespace can be asked, all of it.
    assert {name for name in dir(Cascade) if not name.startswith("_")} == {
        "classify",
        "classify_again_by_hand",
        "forget",
        "labels",
        "model",
        "release",
        "session",
        "teach",
    }
    # And what the extension module's device can be asked about a text's label: these four
    # and nothing that names a vector, a score or the head they are decided with. (`embed`
    # is Amber's: the library refuses it on any other model's key.)
    native = {name for name in dir(_native.Device) if not name.startswith("_")}
    native -= {"embed", "embed_again_by_hand", "check_embed_again"}
    assert {"teach", "classify", "labels", "forget"} <= native
    for word in ("vector", "embed", "score", "head", "margin", "confidence", "logit"):
        assert not any(word in name for name in native), word

    canned = Canned(body=READY)
    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=canned)
    assert client.cascade.model == "cascade" and repr(client.cascade) == "Cascade()"
    labels = [
        Label("billing", "Questions about invoices and refunds.", ["I was charged twice."]),
        {"label": "shipping", "description": "Questions about deliveries."},
    ]
    # Labels that are not labels are refused here, before the device is asked anything.
    asked = len(canned.asked)
    for not_labels in (
        [{"description": "no label"}],
        [{"label": "a", "vector": [0.1, 0.2]}],
        [{"label": "a", "examples": "one text, not a list"}],
        ["billing"],
    ):
        with pytest.raises(ValueError):
            client.cascade.teach("support", not_labels)
    assert len(canned.asked) == asked
    # A device that was never set up sets itself up at its first request. Where the service
    # names no release that can be read, that fails: nothing is taught or sorted, no text
    # is sent and no key is made.
    with pytest.raises(ProtocolError):
        client.cascade.teach("support", labels)
    assert canned.asked[asked:] and all("release/?model=cascade" in url for _, url, _ in canned.asked[asked:])
    # Sorting is refused with nothing asked: labels nobody taught are not there after a
    # set-up either.
    asked = len(canned.asked)
    with pytest.raises(NotSetUpError):
        client.cascade.classify("support", "Why is there an extra charge on my card?")
    assert len(canned.asked) == asked
    assert not any("pages" in url for _, url, _ in canned.asked)
    # Nothing was taught, so nothing is held; a name that could be another file's is refused.
    assert client.cascade.labels("support") is None
    client.cascade.forget("support")
    for name in ("../secret-vectors", "Support", ""):
        with pytest.raises(UnusableError):
            client.cascade.labels(name)
    # The device keeps nothing for a model it was not set up for.
    assert not any(path.name.startswith(("head-", "secret-")) for path in tmp_path.iterdir())

    async def main():
        aclient = AsyncBlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=Canned(body=READY))
        assert await aclient.cascade.labels("support") is None
        with pytest.raises(NotSetUpError):
            await aclient.cascade.classify("support", "a text")

    asyncio.run(main())


def test_the_package_exports_what_it_means_to_and_no_more():
    """Every name a developer can reach, held to a list: a name added is a change to this
    test, and none of them is, returns or holds a secret key, a decrypted score or a vector."""
    import importlib
    import pkgutil

    import blindapi
    from blindapi import _native

    assert sorted(blindapi.__all__) == [
        "ApiKeyError", "AsyncBlindAPI", "BlindAPI", "BlindAPIError", "CapacityError", "KeyRetiredError", "KeysHeld", "NotFoundError",
        "NotSetUpError", "NotSignedInError", "ProtocolError", "RefusedError", "ReleaseError", "ServerError",
        "Session", "SetupProgress", "SignInOffer", "SignedIn", "StoreError", "UnreachableError", "UnusableError",
        "Usage", "Vault",
    ]  # fmt: skip
    modules = sorted(module.name for module in pkgutil.iter_modules(blindapi.__path__))
    assert modules == [
        "__main__", "_aio", "_cli", "_client", "_display", "_model", "_native", "_text", "amber", "cascade", "errors",
        "heron", "playwright", "scribe", "store", "tacet", "types",
    ]  # fmt: skip
    # `python -m blindapi` is the command and runs when it is imported: not looked into here.
    modules.remove("__main__")
    # The extension module: the device, a session, a task, the errors, and a few plain things.
    assert sorted(name for name in dir(_native) if not name.startswith("_")) == [
        "API_KEY_PREFIX", "ApiKeyError", "BlindAPIError", "COMMIT", "CapacityError", "Device", "Display", "KeyRetiredError", "Leaving", "NotFoundError", "NotSetUpError", "NotSignedInError",
        "ProtocolError", "RefusedError", "ReleaseError", "ServerError", "Session", "SignInOffer", "StoreError",
        "TEST_ONLY", "Task", "UnreachableError", "UnusableError", "check_vault", "kept_account", "keys_cut_short", "probe", "program", "still_sending", "trouble", "well_formed_api_key", "write",
    ]  # fmt: skip
    assert sorted(name for name in dir(_native.Device) if not name.startswith("_")) == [
        "begin_sign_in", "check_classify_again", "check_embed_again", "check_teach", "check_text_again", "classify",
        "classify_again_by_hand", "current_session", "embed", "embed_again_by_hand", "end", "finish_sign_in", "follow", "forget",
        "forget_account", "in_service", "keep_account", "key_class", "keys_held", "known", "known_text", "known_to_have_no_label",
        "labels", "mend", "moved_on", "open_session", "put_rest_off", "release", "renew", "renewal_due", "rest_waiting", "send_rest", "session", "session_now", "set_up", "sign",
        "sign_out", "step", "stop_rest", "teach", "text", "text_again_by_hand", "token", "unsign", "usage",
    ]  # fmt: skip
    # No call takes a password: a device signs in from a browser.
    assert not any("password" in name or name in ("sign_up", "verify_email", "sign_in") for name in dir(_native.Device))
    assert not hasattr(BlindAPI, "sign_up") and not hasattr(BlindAPI, "verify_email")
    assert sorted(name for name in dir(_native.Task) if not name.startswith("_")) == [
        "allowed", "browser_errors", "in_the_way", "leaving", "notes", "press_refused", "said", "sent", "stopped",
    ]  # fmt: skip
    # Nothing anywhere in the package is named for what must not leave the library, and
    # nothing in it is for tests: no made-up chain can be let in from Python.
    names = set(dir(_native)) | set(dir(_native.Device)) | set(dir(_native.Task)) | set(dir(_native.Session))
    for module in modules:
        names |= set(dir(importlib.import_module(f"blindapi.{module}")))
    for word in ("secret", "vector", "embed", "score", "logit", "margin", "confidence", "decrypt", "made_up", "test_only"):
        # `embed` and what it returns are Amber's, the one call whose vectors may leave, as
        # the library releases them.
        meant = {"TEST_ONLY", "embed", "embed_again_by_hand", "check_embed_again", "Embedding", "_embedding"}
        found = sorted(name for name in names - meant if word in name.lower())
        assert not found, (word, found)


def test_a_first_request_names_what_is_missing_in_a_sentence(tmp_path):
    """What a first-time user can meet before anything is sent, each as one sentence."""
    # No account: said before anything is asked of the service.
    canned = Canned(body=READY)
    client = BlindAPI("http://127.0.0.1:9", home=tmp_path, transport=canned)
    with pytest.raises(NotSignedInError, match="sign in before the first request"):
        client.tacet.find("Call Dana on (415) 555-0142.")
    assert canned.asked == [] and not any(path.name.startswith("secret-") for path in tmp_path.iterdir())
    # A model the service does not have.
    missing = Canned(status=404, body={"code": "no_release", "detail": "no release is in service"})
    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=missing)
    with pytest.raises(NotFoundError, match="does not have the model heron in service"):
        client.heron.find("Edwin Hubble worked at Mount Wilson Observatory.")
    assert all("release/?model=heron" in url for _, url, _ in missing.asked)
    # A model this library does not know.
    with pytest.raises(UnusableError, match="knows no model called skim"):
        client.device.set_up(models=["skim"])
    # An account that was never switched on for the service, or is at a limit of its own:
    # the refusal with the service's code, which a program reads, and a sentence. It is not
    # "not signed in": the account is.
    for code, about in (("not_granted", "switched on"), ("account_cap", "limit")):
        closed = Canned(status=403, body={"code": code, "detail": "the service's own words", "cap": "daily"})
        client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=closed)
        with pytest.raises(RefusedError) as refused:
            client.tacet.find("Call Dana on (415) 555-0142.")
        assert refused.value.code == code and about in str(refused.value), str(refused.value)
        assert not isinstance(refused.value, NotSignedInError)
        with pytest.raises(RefusedError):
            client.device.set_up(models=["tacet"])
        assert not any(path.name.startswith("secret-") for path in tmp_path.iterdir())
    # A token the service does not take is "not signed in", and so is a 403 that says so.
    for status, body in ((401, {}), (403, {"code": "not_signed_in", "detail": ""})):
        client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=Canned(status, body))
        with pytest.raises(NotSignedInError):
            client.tacet.find("Call Dana on (415) 555-0142.")
    # Asked to slow down: a refusal with the code `throttled`.
    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=Canned(429, {"detail": "slow down"}))
    with pytest.raises(RefusedError) as slowed:
        client.usage()
    assert slowed.value.code == "throttled"
    # A session says why in a sentence, and in one word of the library's own for a program:
    # whatever else a service may say is `service`, and is not shown.
    for state, sent, reason, about in (
        ("queued", {"reason_kind": "capacity"}, "capacity", "This is a capacity problem on our side."),
        ("ended", {"reason_kind": "idle"}, "idle", "after a few minutes without a request"),
        ("failed", {"reason": "a_made_up_code", "detail": "made-up words"}, "service", "on our side"),
        ("a_made_up_state", {"estimate": {"seconds": 30}}, "", "getting your session ready"),
    ):
        waiting = Canned(body={**READY, "bundle": HELD, "state": state, **sent})
        client = holding(BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=waiting))
        session = client.sessions.current()
        assert session.reason == reason and about in session.describe(), session.describe()
        assert "made_up" not in session.describe() and "made-up" not in session.describe()
        assert session.state in ("queued", "starting", "ended", "failed")
    assert session.state == "starting" and session.estimate == 30
    # The callbacks a client is given once are the ones a first request tells.
    heard = []
    client = BlindAPI(
        "http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=missing,
        on_set_up=heard.append, on_session=heard.append,
    )  # fmt: skip
    with pytest.raises(NotFoundError):
        client.tacet.session()
    assert heard == []


class Starting:
    """A service whose session is being started when it is asked for, is still being
    started at the next news, and is ready at the one after."""

    def __init__(self, plan=None):
        self.news = [
            {**READY, "state": "starting", "revision": 1, "estimate": {"seconds": 420}},
            {**READY, "state": "starting", "revision": 2, "estimate": {"seconds": 300}},
            {**READY, "state": "ready", "revision": 3},
        ]
        # (Each names the bundle the device holds: one that names none is no session of its own.)
        self.news = [{**news, "bundle": HELD} for news in self.news]
        if plan is not None:
            self.news = [{**news, "plan": plan} for news in self.news]

    def __call__(self, method, url, headers, body, timeout_seconds):
        news = self.news[0] if len(self.news) == 1 else self.news.pop(0)
        status = 201 if method == "POST" else 200
        return status, [("Content-Type", "application/json")], json.dumps(news).encode()


def test_a_session_that_waits_for_a_machine_says_once_what_the_wait_is(tmp_path, caplog):
    import logging

    from blindapi.tacet import Tacet

    def model(plan=None, on_session=None) -> Tacet:
        native = _native.Device("http://127.0.0.1:9", tmp_path, "tacet", Starting(plan))
        native.sign(TOKEN)
        native._hold_bundle_for_tests(HELD)
        # The namespace as the client makes it, less the set-up before a first request.
        return Tacet(native, None, on_session)

    # Through the callback a client is given: the first line says what the wait is, in the
    # library's own words, and the lines after it do not say it again.
    heard = []
    session = model(on_session=heard.append).session()
    assert session.is_ready and [news.state for news in heard] == ["starting", "starting", "ready"]
    first, second, last = (news.describe() for news in heard)
    wait, line = first.split("\n")
    assert wait.startswith("Starting a machine for this session. This takes a few minutes, once per session")
    assert "after that, requests take seconds" in wait and "on-demand plan" in wait
    assert "The enterprise plan keeps one ready" in wait and "https://blindapi.ai" in wait
    # The line with the seconds says each time that it is once a session.
    assert line == "starting a machine (once per session), about 420 s to go"
    assert second == "starting a machine (once per session), about 300 s to go"
    # Ready, and with it when the session ends and how to end it now: it keeps a machine up.
    assert last == (
        "ready. The session ends after some minutes without a request; end it at once with "
        "client.sessions.end(), or by leaving `with BlindAPI(...) as client:`"
    )
    assert [news.explains_wait for news in heard] == [True, False, False]
    # A caller that follows a session itself has the sentences for as long as it waits.
    assert heard[0].cold_start == wait == heard[1].cold_start and heard[2].cold_start is None
    # An account whose plan keeps a machine ready is told nothing about plans.
    heard.clear()
    model(plan="enterprise", on_session=heard.append).session()
    assert heard[0].cold_start is None and not heard[0].explains_wait
    assert "plan" not in heard[0].describe() and "\n" not in heard[0].describe()
    # A callback given to the call itself hears the same.
    told = []
    model().session(told.append)
    assert told[0].describe() == first

    # The same lines go to the `blindapi.session` logger at INFO, callback or none, in the
    # library's own words, and show only where the program turned logging on: the package
    # itself prints nothing. (How to end a session is the client's line, said once a
    # session it opened.)
    with caplog.at_level(logging.INFO, logger="blindapi"):
        assert model().session().is_ready
    said = [(record.name, record.levelname, record.getMessage()) for record in caplog.records]
    where = "blindapi.session"
    # Every line is a record of its own, so that a log's prefix is before each.
    assert said == [(where, "INFO", line) for line in [*first.split("\n"), second, "ready"]]
    # The minutes are the service's: from when it says the session ends if nothing is sent.
    import datetime

    in_five = datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(minutes=5, seconds=10)
    for written in (in_five.strftime("%Y-%m-%dT%H:%M:%SZ"), in_five.strftime("%Y-%m-%dT%H:%M:%S.%fZ")):
        idle = Canned(body={**READY, "bundle": HELD, "idle_ends_at": written})
        open_one = holding(BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=idle)).sessions.current()
        assert "ends after about 5 minutes without a request" in open_one.describe(), open_one.describe()


def test_a_session_that_got_no_machine_is_an_error_of_its_own(tmp_path):
    failed = {**READY, "state": "failed", "reason_kind": "capacity", "bundle": HELD}
    native = _native.Device("http://127.0.0.1:9", tmp_path, "tacet", Canned(status=201, body=failed))
    native.sign(TOKEN)
    native._hold_bundle_for_tests(HELD)
    # A program that handles what goes wrong on the service's side handles this too.
    with pytest.raises(ServerError, match="capacity problem on our side") as raised:
        native.session(None)
    assert type(raised.value) is CapacityError


def test_the_rest_of_the_keys_is_told_of_twice_to_a_caller_who_did_not_ask_to_watch_it(caplog):
    import logging

    from blindapi._client import _quietly

    megabyte = 1_000_000
    heard = []
    tell = _quietly(heard.append)
    started = "Sending the rest of this device's keys (1561.0 MB): the remainder of the same one-time set-up."
    with caplog.at_level(logging.DEBUG, logger="blindapi"):
        tell(SetupProgress("rest", None, 0, 1561 * megabyte, started))
        for done in (192, 320, 1561):
            tell(SetupProgress("rest", None, done * megabyte, 1561 * megabyte, f"the rest: sent {done}"))
        tell(SetupProgress("whole", None, None, None, "the one-time set-up is complete"))
    # Once when it starts, in the library's sentence, and once when it is all there.
    assert [(progress.stage, progress.line) for progress in heard] == [
        ("rest", started),
        ("whole", "the one-time set-up is complete"),
    ]
    # What is between is the Rust library's to log, at DEBUG (`blindapi.setup`): the
    # callback's filter logs nothing of its own, so no line is said twice.
    assert caplog.records == []


def test_a_folder_that_is_signed_in_signs_its_clients_in(tmp_path):
    # The sign-in a folder keeps (client.sign_in(), or the blindapi command's sign-in) is
    # found by the next client of the folder, for the service it was made with and no other.
    home = tmp_path / "home"
    home.mkdir(mode=0o700)
    (home / "account.json").write_text(json.dumps({"backend": "http://127.0.0.1:9", "token": TOKEN}))
    canned = Canned()
    client = BlindAPI(home=home, transport=canned)
    assert client.base_url == "http://127.0.0.1:9" and client.signed_in and client.token == TOKEN
    client.usage
    assert BlindAPI("http://127.0.0.1:9/", home=home, transport=canned).signed_in
    # Another service is not sent this one's token, and a token given outright comes first.
    assert not BlindAPI("http://127.0.0.1:10", home=home, transport=canned).signed_in
    assert BlindAPI("http://127.0.0.1:9", token="another-made-up-token", home=home, transport=canned).token == "another-made-up-token"
    # With no folder signed in and no address there is nothing to talk to.
    with pytest.raises(ValueError, match="sign this folder in first"):
        BlindAPI(home=tmp_path / "empty")
    # The token is in no repr of the client, kept or not.
    assert TOKEN not in repr(client)


def test_a_set_up_nobody_asked_for_says_so_to_the_library(tmp_path):
    """The library changes Amber's encoder only in a set-up somebody asked for."""

    class Asked:
        key_class = "embeddings"

        def __init__(self):
            self.by_itself = []

        def mend(self, code):
            return "send_keys" if code == "no_bundle" else "not"

        def release(self):
            return "amber-1"

        def set_up(self, tell, by_itself=False):
            self.by_itself.append(by_itself)

        def send_rest(self, tell, again):
            return "not_needed", None

    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=Canned())
    asked = client.device._models["amber"] = Asked()
    assert client.device._mended("amber", "no_bundle") and not client.device._mended("amber", "throttled")
    client.device.set_up(models=["amber"], rest="wait")
    assert asked.by_itself == [True, False]


def test_sessions_are_asked_of_the_device_of_the_model_that_opened_them():
    """Each kind of model has keys of its own, and the service answers a device's session on
    them only. A session a Tacet request opened is found, and ended, through Tacet's device,
    not through the first model's; and a look with nothing opened asks every model's device."""
    from types import SimpleNamespace

    from blindapi._client import Sessions

    class Stand:
        def __init__(self, session=None):
            self.session, self.ended = session, []

        def current_session(self):
            return self.session

        def session_now(self, opened):
            return opened.id

        def end(self, session):
            self.ended.append(session.id)

    texts = SimpleNamespace(id="a-made-up-text-session")
    scribe, tacet = Stand(), Stand(texts)
    sessions = Sessions(scribe, False, [scribe, tacet])
    assert sessions.current() is texts
    sessions._opened, sessions._opened_by = texts, tacet
    sessions._end_what_was_opened()
    assert tacet.ended == [texts.id] and scribe.ended == [] and sessions._opened is None
    # A bare end() ends the session it found.
    # (Whichever device ends it: whose a session is, the library knows from the device's folder.)
    tacet.ended.clear()
    fresh = Sessions(scribe, False, [scribe, tacet])
    fresh.end()
    assert tacet.ended + scribe.ended == [texts.id]


class Answers:
    """A transport that answers by what is asked: `current` to a look for the open session, `followed`
    to a wait for news of one, and nothing much to the rest. It notes every request."""

    def __init__(self, current: dict, followed: dict):
        self.current, self.followed = current, followed
        self.asked: list[str] = []

    def __call__(self, method, url, headers, body, timeout_seconds):
        self.asked.append(f"{method} {url.split('/api/blindapi/')[1].split('?')[0]}")
        said = self.followed if "wait=" in url else self.current if "sessions/current/" in url else {}
        return 200, [("Content-Type", "application/json")], json.dumps(said).encode()

    def ended(self) -> list[str]:
        return [call for call in self.asked if call.endswith("/end/")]


def test_follow_cannot_change_session(tmp_path):
    """A device follows its own session, and the one answer to that is about another device's: that
    one's id, on that one's keys. That is an error and no session: nothing is handed to the caller to
    go on with or to end. Nor is a session of another device's ended that a program came by some
    other way; the device's own is, by its id."""
    ours = {**READY, "bundle": HELD}
    theirs = {**READY, "id": "another-device-s-session", "bundle": "another-device-s-bundle"}
    service = Answers(current=ours, followed=theirs)
    client = holding(BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path / "ours", transport=service))
    session = client.sessions.current()
    assert session.id == ours["id"]
    with pytest.raises(ProtocolError, match="the service answered about another-device-s-session"):
        client.sessions.follow(session)
    assert service.ended() == []
    # The other device's session, as that device finds it: this one ends nothing of it.
    elsewhere = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path / "theirs", transport=Answers(theirs, theirs))
    for device in elsewhere._models.values():
        device._hold_bundle_for_tests(theirs["bundle"])
    found = elsewhere.sessions.current()
    assert found.id == theirs["id"]
    with pytest.raises(RefusedError) as refused:
        client.sessions.end(found)
    assert refused.value.code == "keys_not_ours" and service.ended() == []
    with pytest.raises(RefusedError):
        client.sessions.follow(found)
    # Its own, honestly followed, is its own still, and is what its end ends.
    service.followed = ours
    assert client.sessions.follow(session).id == ours["id"]
    client.sessions.end(session)
    assert service.ended() == [f"POST sessions/{ours['id']}/end/"]


def test_a_session_that_is_over_is_heard_as_over_and_nothing_is_asked_to_end_it(tmp_path):
    """The service names no keys for a session whose keys it has deleted: one that ended because
    they were renewed, or kept their time. The caller that follows its session hears that it is
    over, and why; ending it asks nothing. An answer that names no keys for a session that is not
    over is no answer about this device's session."""
    ours = {**READY, "bundle": HELD}
    over = {**READY, "state": "ended", "reason_kind": "keys_replaced", "bundle": None}
    service = Answers(current=ours, followed=over)
    client = holding(BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=service))
    session = client.sessions.current()
    ended = client.sessions.follow(session)
    assert ended.is_over and ended.id == session.id and ended.reason == "keys_replaced"
    client.sessions.end(ended)
    assert service.ended() == []
    service.followed = {**READY, "bundle": None}
    with pytest.raises(RefusedError) as refused:
        client.sessions.follow(session)
    assert refused.value.code == "keys_not_ours"


def test_any_session_of_the_devices_is_followed_and_ended(tmp_path):
    """Whose a session is, the device's folder says: for whichever kind of model, also where this
    client never opened it (heard through a callback, or in another program), and after a key
    change, when the session that took its place stands for it."""
    old, new = "a-bundle-before", "the-bundle-now"
    noted = {"release": "tacet-1", "params_sha256": "", "bundle": new, "size": 1, "part_size": 1, "parts": 1, "done": True, "before": [old]}
    (tmp_path / "spans-upload.json").write_text(json.dumps(noted))
    first = {**READY, "id": "the-first-session", "bundle": old}
    now = {**READY, "id": "the-one-in-its-place", "bundle": new}
    # As a caller holds it: from the callback of a client that opened it before the key change.
    earlier = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path / "earlier", transport=Answers(first, first))
    for device in earlier._models.values():
        device._hold_bundle_for_tests(old)
    held = earlier.sessions.current()
    service = Answers(current=now, followed=now)
    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=service)
    followed = client.sessions.follow(held)
    assert followed.id == now["id"] and client.sessions.follow(followed).id == now["id"]
    client.sessions.end(followed)
    client.sessions.end(held)
    assert service.ended() == [f"POST sessions/{now['id']}/end/"] * 2
    # Another device's is refused still.
    stranger = {**READY, "id": "a-stranger-s", "bundle": "a-stranger-s-bundle"}
    other = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path / "other", transport=Answers(stranger, stranger))
    for device in other._models.values():
        device._hold_bundle_for_tests(stranger["bundle"])
    with pytest.raises(RefusedError) as refused:
        client.sessions.end(other.sessions.current())
    assert refused.value.code == "keys_not_ours" and len(service.ended()) == 2
