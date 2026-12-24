"""BlindAPI: models that run in the cloud on data only this device can read.

    import logging

    from blindapi import BlindAPI

    # Show what the client is doing as it works. Without this line the library logs nothing.
    logging.basicConfig(level=logging.INFO)

    client = BlindAPI("https://...")
    # Once per device: this shows an address and a code to allow in a browser.
    client.sign_in()
    # The first request to a model sets this device up for it: keys made here and sent.
    client.tacet.find("Call Dana on (415) 555-0142.").redacted
    client.heron.find("Edwin Hubble worked at Mount Wilson Observatory.").spans
    client.scribe.run(browser, "Sign in to my Acme account.", vault)
    client.cascade.classify("support", "Why is there an extra charge on my card?")
    # End the session: an open one keeps a machine running.
    client.close()

``AsyncBlindAPI`` is the same for ``asyncio``. ``blindapi.playwright`` runs a task on a
Playwright page.
"""

import logging as _logging
import warnings as _warnings

from blindapi import _native
from blindapi._aio import AsyncBlindAPI
from blindapi._client import BlindAPI
from blindapi._native import Session, SignInOffer
from blindapi.errors import (
    ApiKeyError,
    BlindAPIError,
    CapacityError,
    KeyRetiredError,
    NotFoundError,
    NotSetUpError,
    NotSignedInError,
    ProtocolError,
    RefusedError,
    ReleaseError,
    ServerError,
    StoreError,
    UnreachableError,
    UnusableError,
)
from blindapi.types import KeysHeld, SetupProgress, SignedIn, Usage, Vault

# The library logs under `blindapi` (`blindapi.setup`, `blindapi.session`, `blindapi.request`,
# `blindapi.http`) and shows nothing until the program configures logging: a library adds no
# handler of its own but this one, which keeps Python from printing its warnings where nobody asked.
_logging.getLogger("blindapi").addHandler(_logging.NullHandler())

# A build for tests takes a made-up set of encryption parameters that no service runs on. It
# is what `uv sync` makes in this repo, never what a wheel holds, and it says so.
if _native.TEST_ONLY:
    _warnings.warn(
        "this blindapi is a build for the library's own tests (the test-only feature); a wheel "
        "for users comes from scripts/build-wheel.sh",
        RuntimeWarning,
        stacklevel=2,
    )

__all__ = [
    "ApiKeyError",
    "AsyncBlindAPI",
    "BlindAPI",
    "BlindAPIError",
    "CapacityError",
    "KeyRetiredError",
    "KeysHeld",
    "NotFoundError",
    "NotSetUpError",
    "NotSignedInError",
    "ProtocolError",
    "RefusedError",
    "ReleaseError",
    "ServerError",
    "Session",
    "SetupProgress",
    "SignInOffer",
    "SignedIn",
    "StoreError",
    "UnreachableError",
    "UnusableError",
    "Usage",
    "Vault",
]
