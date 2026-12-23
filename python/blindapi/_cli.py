"""The ``blindapi`` command: the library from a terminal.

It is the Rust library's own program, the one its ``blindapi`` binary is, carried inside
this package: every command, word and file is that program's (``blindapi --help`` prints its
usage). This starts it with the command line's arguments and ends with its exit status.
"""

from __future__ import annotations

import signal
import sys


def main() -> None:
    try:
        # What the program says goes to the process's own output, past Python's.
        sys.stdout.flush()
        sys.stderr.flush()
        # Ctrl-C ends it as it ends any program: Python's own handler would wait for the
        # program to return first.
        signal.signal(signal.SIGINT, signal.SIG_DFL)
        from blindapi import _native

        if sys.argv[1:] == ["--version"]:
            from importlib.metadata import version

            built = f"commit {_native.COMMIT} of https://github.com/blindapi/blindapi-client" if _native.COMMIT else "a commit nobody told the build"
            print(f"blindapi {version('blindapi')}, built from {built}")
            return
        # After a first answer the program leaves the rest of the device's keys to a
        # process of its own: this is the command that starts it again for that.
        status = _native.program(sys.argv[1:], [sys.executable, "-m", "blindapi"])
    except KeyboardInterrupt:
        status = 130
    sys.exit(status)
