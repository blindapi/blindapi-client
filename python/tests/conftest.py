"""What the tests share.

The tests that run against the service itself need the service's own code and are not in the
public repository."""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

CLIENT = Path(__file__).resolve().parents[2]


def at_a_terminal(source: str, *words: str, answer: str = "", when: str = "", columns: int = 80, **env: str) -> tuple[str, str, int]:
    """Run a program at a terminal of its own, as a person starts one: its standard output (a
    pipe), all that the terminal showed, and its exit status. Once the terminal shows `when`,
    `answer` is typed."""
    import fcntl
    import pty
    import struct
    import termios

    leader, follower = pty.openpty()
    fcntl.ioctl(leader, termios.TIOCSWINSZ, struct.pack("HHHH", 40, columns, 0, 0))
    process = subprocess.Popen(  # noqa: S603
        [sys.executable, "-c", source, *words],
        stdin=follower,
        stdout=subprocess.PIPE,
        stderr=follower,
        start_new_session=True,
        preexec_fn=lambda: fcntl.ioctl(2, termios.TIOCSCTTY, 0),
        env={**{name: value for name, value in os.environ.items() if name not in ("CI", "BLINDAPI_PROGRESS")}, "TERM": "xterm", "PYTHONWARNINGS": "ignore", **env},
    )
    os.close(follower)
    shown, typed = b"", not answer
    while True:
        try:
            piece = os.read(leader, 65536)
        except OSError:
            break
        if not piece:
            break
        shown += piece
        if not typed and when.encode() in shown:
            os.write(leader, answer.encode())
            typed = True
    printed = process.stdout.read().decode()
    status = process.wait(60)
    os.close(leader)
    return printed, shown.decode(errors="replace"), status
