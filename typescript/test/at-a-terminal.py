"""Runs a program at a terminal of its own, types into it, and says what came of it.

    python3 at-a-terminal.py COLUMNS SCRIPT PROGRAM...

SCRIPT is JSON, a list of [what, keys]: once `what` was written to the terminal since the keys
before, `keys` are typed. Prints JSON: what the program wrote, how it ended, and whether the
terminal's settings at the end are the ones it had. Standard library only; needs Unix.
"""

import fcntl
import json
import os
import pty
import select
import struct
import sys
import termios

columns, script, program = int(sys.argv[1]), json.loads(sys.argv[2]), sys.argv[3:]
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, columns, 0, 0))
# (Asked on this side: some systems take the other one away with the program whose it was.)
before = termios.tcgetattr(master)
child = os.fork()
if child == 0:
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    for end in range(3):
        os.dup2(slave, end)
    os.closerange(3, 256)
    os.execvp(program[0], program)
written, seen, status = b"", 0, None
while True:
    some = os.read(master, 65536) if select.select([master], [], [], 0.05)[0] else b""
    if some:
        written += some
        if script and script[0][0].encode() in written[seen:]:
            seen = len(written)
            os.write(master, script.pop(0)[1].encode())
    elif status is not None:
        break
    else:
        done, how = os.waitpid(child, os.WNOHANG)
        status = how if done else None
print(json.dumps({"written": written.decode(), "code": os.waitstatus_to_exitcode(status), "same": termios.tcgetattr(master)[:4] == before[:4], "left": script}))
