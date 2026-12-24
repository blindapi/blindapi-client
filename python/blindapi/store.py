"""A store of the program's own, in the folder's place: for a machine whose disk is not kept
(a container, a platform that wipes it at every restart). ``BlindAPI(store=...)``.

Everything the library keeps there is sealed with ``BLINDAPI_STORE_KEY`` (32 random bytes, in
hexadecimal or base64), each thing bound to its name: whoever runs the store can't read it,
the secret key included, and can't move a thing under another name. Whoever has both the
store's contents and the store key can read all of it. What the store's operator can still do
is give back an older value it once held, or delete one, and so set back a key's count: use a
store you trust not to be rolled back or emptied, though not to be read.

What the library depends on and can't check: ``get`` sees every write that has completed, from
any program (no replica or cache that lags behind), and ``compare_and_set`` is one step for each
name. Where one storage holds several devices under prefixes of your own, give each its own
store key.
"""

from __future__ import annotations

from typing import Optional, Protocol


class Store(Protocol):
    """What a store has to do. Each method is one call to the storage; the library calls them
    from threads of its own."""

    def get(self, name: str) -> Optional[bytes]:
        """The whole of a thing, or ``None`` where there is none."""
        ...

    def put(self, name: str, value: bytes) -> None:
        """Keep ``value`` under ``name``, in place of what was there."""
        ...

    def remove(self, name: str) -> None:
        """Forget a thing; nothing happens where there was none."""
        ...

    def compare_and_set(self, name: str, expected: Optional[bytes], value: bytes) -> bool:
        """Keep ``value`` under ``name`` only if what is there is ``expected`` byte for byte
        (``None``: nothing is there), in one step that no other write comes between, and say
        whether it was kept. A key's count depends on this: a store without it is refused."""
        ...
