"""What the tests share.

The tests that run against the service itself need the service's own code and are not in the
public repository."""

from __future__ import annotations

from pathlib import Path

CLIENT = Path(__file__).resolve().parents[2]
