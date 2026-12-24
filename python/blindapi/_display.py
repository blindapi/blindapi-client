"""What a person at a terminal sees while a call runs: the library's own display.

It is drawn on standard error by the library, only while a call of the program's is running,
and it is off the screen before that call returns. It shows only where the program asked for it
(``progress=True``, or ``BLINDAPI_PROGRESS=1``): with nothing said, the library writes nothing.
"""

from __future__ import annotations

import contextlib
import functools
import os
from typing import Any, Callable, Iterator, Optional, TypeVar

from blindapi import _native

F = TypeVar("F", bound=Callable[..., Any])


#: The program's one display: its clients draw at one terminal.
_program: Optional[_native.Display] = None


def _the_programs(asked_for: bool) -> _native.Display:
    global _program
    if _program is None or (asked_for and not _program.there):
        _program = _native.Display(True if asked_for else None)
    return _program


class Display:
    """One client's part of the display. ``progress`` is what the program said of it: ``True``
    shows it, ``None`` leaves it to ``BLINDAPI_PROGRESS`` (``blindapi::shown::by_itself``)."""

    def __init__(self, progress: Optional[bool] = False):
        self.native = _native.Display(False) if progress is False else _the_programs(progress is True)

    @property
    def on(self) -> bool:
        return self.native.there

    @property
    def shows_offers(self) -> bool:
        """Whether what a person has to act on (a sign-in's address and code) is sure to be seen
        in it. The library draws nothing at a terminal of a few columns."""
        try:
            columns = os.get_terminal_size(2).columns
        except OSError:
            columns = 0
        return self.on and not 0 < columns < 40

    @contextlib.contextmanager
    def staying(self) -> Iterator[bool]:
        """While the program waits for the last of its keys and for nothing else."""
        with self.during() as drawn:
            if drawn:
                self.native.staying()
            yield drawn

    @contextlib.contextmanager
    def during(self) -> Iterator[bool]:
        """While a call of the program's runs. Calls inside calls are one."""
        if not self.on:
            yield False
            return
        self.native.begin()
        try:
            yield True
        finally:
            self.native.end()

    def heard_by(self, callback: Optional[Callable[..., Any]]) -> Optional[Callable[..., Any]]:
        """The program's own callback, with the display off the screen for it: it may print."""
        if callback is None:
            return None

        def heard(*arguments: Any) -> Any:
            self.native.settle()
            return callback(*arguments)

        return heard


def shown(method: F) -> F:
    """A call of the program's on something that has a ``_display``."""

    @functools.wraps(method)
    def call(self, *arguments, **named):
        with self._display.during():
            return method(self, *arguments, **named)

    return call  # type: ignore[return-value]
