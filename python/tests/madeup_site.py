"""A made-up site with one sign-in form, on 127.0.0.1, that records what was submitted."""

from __future__ import annotations

import threading
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs

PAGES = Path(__file__).resolve().parents[2] / "e2e" / "site"
SIGN_IN = (PAGES / "signin.html").read_text()
DONE = (PAGES / "done.html").read_text()


class Site:
    def __init__(self, server: ThreadingHTTPServer):
        self.url = f"http://127.0.0.1:{server.server_address[1]}"
        self.submitted: list[dict[str, str]] = []


@contextmanager
def running():
    site: Site

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args) -> None:
            pass

        def page(self, body: str) -> None:
            data = body.encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self) -> None:
            self.page(DONE if self.path == "/done" else SIGN_IN)

        def do_POST(self) -> None:
            length = int(self.headers.get("Content-Length", 0))
            form = parse_qs(self.rfile.read(length).decode(), keep_blank_values=True)
            site.submitted.append({name: values[0] for name, values in form.items()})
            self.send_response(303)
            self.send_header("Location", "/done")
            self.end_headers()

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    site = Site(server)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield site
    finally:
        server.shutdown()
        server.server_close()
        thread.join()
