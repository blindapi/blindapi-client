"""What a person at a terminal sees. Each program here runs at a terminal of its
own, against a service that is a canned answer: nothing is computed and no key is made."""

from __future__ import annotations

import pytest
from conftest import at_a_terminal

WAITS = """
import json, logging, sys, tempfile, time
from blindapi import _native, BlindAPI
from blindapi._display import Display
from blindapi.tacet import Tacet

states = ["starting", "starting", "ready"]

def service(method, url, headers, body, timeout_seconds):
    time.sleep(0.5)
    said = {"id": "a-made-up-session", "state": states.pop(0) if len(states) > 1 else states[0],
            "revision": 3 - len(states), "created_at": "2026-01-01T00:00:00Z", "bundle": "a-made-up-bundle"}
    return (201 if method == "POST" else 200), [("Content-Type", "application/json")], json.dumps(said).encode()

if sys.argv[1] == "logged":
    logging.basicConfig(level=logging.INFO)
display = Display({"off": False, "asked": True}.get(sys.argv[1]))
native = _native.Device("http://127.0.0.1:9", tempfile.mkdtemp(), "tacet", service, False, display.native)
native.sign("a-made-up-token-for-this-test")
# (A session is this device's only where it names the device's own bundle, and this test makes none.)
native._hold_bundle_for_tests("a-made-up-bundle")
print(Tacet(native, display=display).session().state)
"""


def test_a_wait_is_shown_where_it_was_asked_for_and_is_off_the_screen_when_the_call_returns():
    for how, env in (("asked", {}), ("itself", {"BLINDAPI_PROGRESS": "1"})):
        printed, shown, status = at_a_terminal(WAITS, how, **env)
        assert status == 0 and printed == "ready\n", shown
        assert "Starting a machine" in shown and "\x1b[" in shown, how
    # And nothing where nobody asked, or the program said no whatever the variable says.
    for how, env in (("itself", {}), ("itself", {"BLINDAPI_PROGRESS": "0"}), ("off", {"BLINDAPI_PROGRESS": "1"})):
        printed, shown, status = at_a_terminal(WAITS, how, **env)
        assert (printed, shown, status) == ("ready\n", "", 0), (how, env)
    printed, shown, status = at_a_terminal(WAITS, "logged")
    assert "INFO:blindapi.session:" in shown and "\x1b[" not in shown


SIGN_IN = """
import json, tempfile
from blindapi import BlindAPI, BlindAPIError

def service(method, url, headers, body, timeout_seconds):
    if url.endswith("start/"):
        said = {"device_code": "a-made-up-device-secret", "user_code": "WDJB-MJHT", "verification_uri": "http://127.0.0.1:9/device",
                "verification_uri_complete": None, "expires_in": 600, "interval": 1}
        return 200, [("Content-Type", "application/json")], json.dumps(said).encode()
    import time
    time.sleep(1)
    return 400, [("Content-Type", "application/json")], b'{"error": "access_denied"}'

try:
    BlindAPI("http://127.0.0.1:9", home=tempfile.mkdtemp(), transport=service).sign_in()
except BlindAPIError as error:
    print(type(error).__name__)
"""


@pytest.mark.parametrize("columns", [80, 30, 20, 5])
def test_a_sign_in_shows_its_address_and_code_at_any_terminal(columns):
    printed, shown, status = at_a_terminal(SIGN_IN, columns=columns)
    assert status == 0 and printed == "RefusedError\n", shown
    assert "WDJB-MJHT" in shown and "http://127.0.0.1:9/device" in shown, shown
