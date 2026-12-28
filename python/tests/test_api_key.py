"""An API key made in the app signs a program's calls as a device's sign-in does, with no
service behind it: which one is used, what a key the service refuses raises, and that the key
shows nowhere."""

from __future__ import annotations

from types import SimpleNamespace

import pytest
from test_wrappers import TOKEN, Canned, holding

from blindapi import ApiKeyError, AsyncBlindAPI, BlindAPI, NotSignedInError, _native

# Made up: no service gave this out.
KEY = "blindapi_key_madeUp0123456789madeUp0123456789madeUp0123456789x"
USAGE = {"totals": {"pages": 0, "ciphertexts": 0, "compute_seconds": 0.0}, "pages": []}


def signed_with(client: BlindAPI, canned: Canned) -> str:
    client.usage()
    return canned.asked[-1][2]["Authorization"].removeprefix("Bearer ")


def test_what_the_program_passes_comes_first_then_the_api_key_then_the_token(tmp_path, monkeypatch):
    canned = Canned(body=USAGE)
    make = lambda **given: BlindAPI("http://127.0.0.1:9", home=tmp_path, transport=canned, **given)  # noqa: E731
    monkeypatch.setenv("BLINDAPI_TOKEN", "from-the-environment")
    assert signed_with(make(), canned) == "from-the-environment"
    monkeypatch.setenv("BLINDAPI_API_KEY", KEY)
    assert signed_with(make(), canned) == KEY
    assert signed_with(make(token=TOKEN), canned) == TOKEN
    assert signed_with(make(api_key="blindapi_key_passedPASSED0123456789passedPASSED0123456789passe"), canned) == "blindapi_key_passedPASSED0123456789passedPASSED0123456789passe"  # gitleaks:allow (made up)
    with pytest.raises(ValueError, match="not both"):
        make(api_key=KEY, token=TOKEN)
    assert signed_with(AsyncBlindAPI("http://127.0.0.1:9", api_key="blindapi_key_passedPASSED0123456789passedPASSED0123456789passe", home=tmp_path, transport=canned)._client, canned) == "blindapi_key_passedPASSED0123456789passedPASSED0123456789passe"  # gitleaks:allow (made up)


@pytest.mark.parametrize(
    ("body", "words"),
    [
        ({"code": "signed_out", "reason": "revoked"}, "revoked"),
        ({"code": "signed_out", "reason": "expired"}, "run out"),
        ({"code": "not_signed_in"}, "copied whole"),
    ],
)
def test_a_key_the_service_refuses_says_where_a_new_one_comes_from(tmp_path, body, words):
    client = BlindAPI("http://127.0.0.1:9", api_key=KEY, home=tmp_path, transport=Canned(401, body))
    with pytest.raises(ApiKeyError) as refused:
        client.usage()
    text = str(refused.value)
    assert isinstance(refused.value, NotSignedInError)
    assert words in text and "https://app.blindapi.ai" in text and "sign in again" not in text and KEY not in text
    # A device's sign-in with the same answer is told to sign in again.
    device = BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path / "device", transport=Canned(401, body))
    with pytest.raises(NotSignedInError) as signed_out:
        device.usage()
    assert not isinstance(signed_out.value, ApiKeyError) and "sign in again" in str(signed_out.value)


def test_a_key_shows_nowhere_and_signing_out_leaves_it_and_the_folder_alone(tmp_path):
    canned = Canned(body=USAGE)
    client = BlindAPI("http://127.0.0.1:9", api_key=KEY, home=tmp_path, transport=canned)
    shown = [repr(client), str(client), repr(client.device), repr(client.scribe), repr(client.sessions)]
    assert not any(KEY in text for text in shown) and repr(client) == "BlindAPI('http://127.0.0.1:9', signed in)"
    asked = len(canned.asked)
    client.sign_out()
    # Nothing was asked of the service: the key stays valid for other programs.
    assert len(canned.asked) == asked and not client.signed_in
    assert KEY.startswith(_native.API_KEY_PREFIX)


@pytest.mark.parametrize(
    ("given", "says"),
    [
        ({"api_key": ""}, "api_key is empty"),
        ({"token": "  "}, "token is empty"),
        ({"api_key": "", "token": TOKEN}, "api_key is empty"),
        ({"api_key": "blindapi_madeUpButNotAKey"}, "not an API key"),
        ({"api_key": "blindapi_key_x"}, "not an API key"),
        ({"api_key": " " + KEY}, "spaces around it"),
        ({"token": TOKEN + "\n"}, "spaces around it"),
        ({"token": "blindapi_key_x"}, "not an API key"),
    ],
)
def test_a_credential_that_cant_be_used_is_an_error_and_never_a_reason_to_take_another(tmp_path, monkeypatch, given, says):
    monkeypatch.setenv("BLINDAPI_API_KEY", KEY)
    monkeypatch.setenv("BLINDAPI_TOKEN", "from-the-environment")
    with pytest.raises(ValueError, match=says) as refused:
        BlindAPI("http://127.0.0.1:9", home=tmp_path, transport=Canned(body=USAGE), **given)
    assert "madeUpButNotAKey" not in str(refused.value)
    monkeypatch.setenv("BLINDAPI_API_KEY", "not-a-key-at-all")
    with pytest.raises(ValueError, match="BLINDAPI_API_KEY is not an API key"):
        BlindAPI("http://127.0.0.1:9", home=tmp_path, transport=Canned(body=USAGE))


def test_a_key_never_goes_to_the_service_a_folder_was_signed_in_to(tmp_path, monkeypatch):
    monkeypatch.delenv("BLINDAPI_BASE_URL", raising=False)
    saved = Canned(body=USAGE)
    BlindAPI("http://127.0.0.1:8", token=TOKEN, home=tmp_path, transport=saved)._native.keep_account()
    kept = (tmp_path / "account.json").read_bytes()
    # A key with no service named is refused, not sent to the folder's.
    with pytest.raises(ValueError, match="no service address"):
        BlindAPI(api_key=KEY, home=tmp_path, transport=saved)
    named = Canned(body=USAGE)
    client = BlindAPI("http://127.0.0.1:9", api_key=KEY, home=tmp_path, transport=named)
    client.usage()
    assert {url.split("/api/")[0] for _, url, _ in named.asked} == {"http://127.0.0.1:9"} and saved.asked == []
    # Signing out asks nothing (no session was opened) and leaves the folder's own sign-in, byte
    # for byte; closing afterwards has nothing to end and raises nothing.
    asked = len(named.asked)
    client.sign_out()
    client.close()
    assert len(named.asked) == asked and (tmp_path / "account.json").read_bytes() == kept


def test_a_variable_is_held_to_the_same_rules(tmp_path, monkeypatch):
    for name, value, says in (("BLINDAPI_TOKEN", TOKEN + " ", "spaces around it"), ("BLINDAPI_TOKEN", "blindapi_key_x", "not an API key"), ("BLINDAPI_API_KEY", KEY + "\n", "spaces around it")):
        monkeypatch.setenv(name, value)
        with pytest.raises(ValueError, match=says):
            BlindAPI("http://127.0.0.1:8", home=tmp_path, transport=Canned(body=USAGE))
        monkeypatch.delenv(name)


def test_a_variable_that_is_set_and_empty_is_an_error(tmp_path, monkeypatch):
    BlindAPI("http://127.0.0.1:8", token=TOKEN, home=tmp_path, transport=Canned(body=USAGE))._native.keep_account()
    for name in ("BLINDAPI_API_KEY", "BLINDAPI_TOKEN"):
        monkeypatch.setenv(name, " ")
        with pytest.raises(ValueError, match=f"{name} is set but empty"):
            BlindAPI("http://127.0.0.1:8", home=tmp_path, transport=Canned(body=USAGE))
        monkeypatch.delenv(name)


def test_signing_out_goes_on_when_the_session_cannot_be_ended(tmp_path):
    def unreachable(method, url, headers, body, timeout_seconds):
        raise OSError("the service is out of reach")

    client = holding(BlindAPI("http://127.0.0.1:9", api_key=KEY, home=tmp_path, transport=unreachable))
    # As if a request had opened a session, which the service now can't be asked about.
    client.sessions._opened, client.sessions._opened_by = SimpleNamespace(id="a-made-up-session-id"), client._native
    with pytest.raises(Exception):
        client.sign_out()
    assert not client.signed_in
    # The session is still known, for a try once the service answers again.
    assert client.sessions._opened is not None


def test_signing_out_unsigns_the_client_whatever_fails_on_the_way(tmp_path):
    def unreachable(method, url, headers, body, timeout_seconds):
        raise OSError("the session's lookup failed" if "sessions" in url else "the sign-out failed")

    client = holding(BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=unreachable))
    client._native.keep_account()
    # Neither the session's end nor the service's sign-out can be asked for.
    client.sessions._opened, client.sessions._opened_by = SimpleNamespace(id="a-made-up-session-id"), client._native
    with pytest.raises(Exception) as raised:
        client.sign_out()
    assert not client.signed_in and not (tmp_path / "account.json").exists()
    # The first failure is the one raised: the session's, before the service's sign-out.
    assert "session's lookup" in str(raised.value)


def test_ctrl_c_while_signing_out_still_unsigns_the_client_and_stops_it(tmp_path):
    def interrupted(method, url, headers, body, timeout_seconds):
        if "sessions" in url:
            raise KeyboardInterrupt
        raise OSError("the sign-out failed")

    client = holding(BlindAPI("http://127.0.0.1:9", token=TOKEN, home=tmp_path, transport=interrupted))
    client._native.keep_account()
    client.sessions._opened, client.sessions._opened_by = SimpleNamespace(id="a-made-up-session-id"), client._native
    # Ctrl-C while the session is ended, then an error from the service's sign-out: every step
    # is still taken, and the interrupt is what is raised, so the program stops.
    with pytest.raises(KeyboardInterrupt):
        client.sign_out()
    assert not client.signed_in and not (tmp_path / "account.json").exists()
    # The made-up session is forgotten, so that the end at exit doesn't try it again here.
    client.sessions._opened = None
