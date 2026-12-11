"""A fake SearXNG on loopback: fixed JSON per query, and a log of every request it answered.

Replay only. The payloads come from corpus.py, keyed by the exact `q=` value wsc sends; an
unknown query is answered with a fixed empty result list and counted as a miss, so a changed
spelling shows up in the request log rather than silently measuring different data.
"""

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

import corpus


class _State:
    def __init__(self):
        self.lock = threading.Lock()
        self.requests = []
        self.misses = []

    def note(self, path, query, status, size):
        with self.lock:
            self.requests.append(
                {"path": path, "q": query, "status": status, "bytes": size}
            )

    def miss(self, query):
        with self.lock:
            self.misses.append(query)


class _Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *args):
        pass

    def _send(self, status, body):
        raw = body.encode("utf-8") if isinstance(body, str) else body
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=UTF-8")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)
        return raw

    def do_GET(self):
        parsed = urlparse(self.path)
        params = parse_qs(parsed.query, keep_blank_values=True)
        query = params.get("q", [""])[0]
        state = self.server.state
        if parsed.path != "/search":
            raw = self._send(404, json.dumps({"error": "not found"}))
            state.note(parsed.path, query, 404, len(raw))
            return
        payload = None if self.server.force_empty else corpus.CASES.get(query)
        if payload is None:
            state.miss(query)
            payload = corpus.EMPTY
        body = json.dumps(payload, ensure_ascii=False, indent=2)
        raw = self._send(200, body)
        state.note(parsed.path, query, 200, len(raw))


class FakeSearx:
    """The server as a context manager: `url`, `requests` and `misses` on the instance."""

    def __init__(self):
        self.state = _State()
        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
        self.httpd.daemon_threads = True
        self.httpd.state = self.state
        self.httpd.force_empty = False
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)

    @property
    def url(self):
        host, port = self.httpd.server_address[:2]
        return "http://%s:%d" % (host, port)

    @property
    def requests(self):
        with self.state.lock:
            return list(self.state.requests)

    @property
    def misses(self):
        with self.state.lock:
            return list(self.state.misses)

    @property
    def force_empty(self):
        return self.httpd.force_empty

    @force_empty.setter
    def force_empty(self, value):
        self.httpd.force_empty = bool(value)

    def clear(self):
        with self.state.lock:
            self.state.requests = []
            self.state.misses = []

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.httpd.shutdown()
        self.httpd.server_close()


if __name__ == "__main__":
    server = FakeSearx()
    with server:
        print(server.url, flush=True)
        try:
            while True:
                if input().strip() in ("q", "quit"):
                    break
        except EOFError:
            pass
