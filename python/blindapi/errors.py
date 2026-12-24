"""What can go wrong in a way the caller hears about.

A reply that does not open is not among them: that ends a task quietly (its stop reason
is ``dropped``) and is no error anyone reports.

``KeyRetiredError`` is a ``NotSetUpError``: this device no longer uses its secret key,
because too many replies under it did not pass the device's checks or as many requests
were sent under it as one key is used for. It is raised by a request that was under way
when that happened; the next request, or the next ``session()``, makes a new key and sends
its keys first, by itself, and the device works as before.

``ApiKeyError`` is a ``NotSignedInError``: the service doesn't take the API key the client was
given, because it was revoked, its time is up or it is no key of the service's. Its words say
which; signing in again doesn't help, a new key from the app does.

``CapacityError`` is a ``ServerError``: the service had no machine for the session and stopped
looking. What was uploaded is still there. Try again after a while, not at once.
"""

from blindapi._native import (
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

__all__ = [
    "ApiKeyError",
    "BlindAPIError",
    "CapacityError",
    "KeyRetiredError",
    "NotFoundError",
    "NotSetUpError",
    "NotSignedInError",
    "ProtocolError",
    "RefusedError",
    "ReleaseError",
    "ServerError",
    "StoreError",
    "UnreachableError",
    "UnusableError",
]
