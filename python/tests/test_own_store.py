"""A store of the program's own in the folder's place: what it has to offer, and that everything in
it is sealed. (That two clients on one store are one device needs the service, and is tested where it runs.)"""

from __future__ import annotations

import threading
from typing import Optional

import pytest
from test_wrappers import TOKEN, Canned

from blindapi import BlindAPI

# Made up: no program uses it.
KEY = "5a" * 32


class Kept:
    """A store in memory, as a database is: one lock makes compare_and_set one step."""

    def __init__(self):
        self.things: dict[str, bytes] = {}
        self.lock = threading.Lock()

    def get(self, name: str) -> Optional[bytes]:
        return self.things.get(name)

    def put(self, name: str, value: bytes) -> None:
        self.things[name] = bytes(value)

    def remove(self, name: str) -> None:
        self.things.pop(name, None)

    def compare_and_set(self, name: str, expected: Optional[bytes], value: bytes) -> bool:
        with self.lock:
            if self.things.get(name) != expected:
                return False
            self.things[name] = bytes(value)
            return True


def test_a_store_has_to_compare_and_set_and_needs_its_key(tmp_path, monkeypatch):
    make = lambda **given: BlindAPI("http://127.0.0.1:9", token=TOKEN, transport=Canned(), **given)  # noqa: E731
    monkeypatch.delenv("BLINDAPI_STORE_KEY", raising=False)
    with pytest.raises(ValueError, match="BLINDAPI_STORE_KEY"):
        make(store=Kept())
    monkeypatch.setenv("BLINDAPI_STORE_KEY", "too short")
    with pytest.raises(ValueError, match="32 bytes"):
        make(store=Kept())
    monkeypatch.setenv("BLINDAPI_STORE_KEY", KEY)

    class Plain:
        get, put, remove = Kept.get, Kept.put, Kept.remove

    with pytest.raises(TypeError, match="compare_and_set"):
        make(store=Plain())
    with pytest.raises(ValueError, match="not both"):
        make(store=Kept(), home=tmp_path)
    client = make(store=Kept())
    assert repr(client.device) == "Device(store)"


def test_what_goes_into_the_store_is_sealed(monkeypatch):
    monkeypatch.setenv("BLINDAPI_STORE_KEY", KEY)
    store = Kept()
    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, transport=Canned(), store=store)
    client._native.keep_account()
    assert list(store.things) == ["account.json"]
    sealed = store.things["account.json"]
    assert sealed.startswith(b"blindapi-sealed-1:") and TOKEN.encode() not in sealed
    client._native.forget_account()
    assert store.things == {}


def test_a_store_method_has_to_be_callable_and_its_lookup_says_nothing(monkeypatch):
    monkeypatch.setenv("BLINDAPI_STORE_KEY", KEY)

    class Odd(Kept):
        compare_and_set = "not callable"

    with pytest.raises(TypeError, match="compare_and_set") as refused:
        BlindAPI("http://127.0.0.1:9", token=TOKEN, transport=Canned(), store=Odd())

    class Raising(Kept):
        @property
        def put(self):
            raise RuntimeError("postgres://user:a-made-up-password@db.example")

    with pytest.raises(TypeError) as raised:
        BlindAPI("http://127.0.0.1:9", token=TOKEN, transport=Canned(), store=Raising())
    assert "made-up-password" not in str(raised.value) and raised.value.__context__ is None or "made-up-password" not in repr(raised.value)


def test_home_none_is_the_default_folder_never_the_working_directory(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv("BLINDAPI_HOME", str(tmp_path / "home"))
    client = BlindAPI("http://127.0.0.1:9", token=TOKEN, transport=Canned(), home=None)
    client._native.keep_account()
    assert (tmp_path / "home" / "account.json").exists() and not (tmp_path / "account.json").exists()
