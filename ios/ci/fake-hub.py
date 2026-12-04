"""fake-hub.py <snapshot.json> <port>: a stand-in for String's phone link (phone_link/serve.rs) on the build machine,
so the simulator can pair and fetch a made-up library. Loopback only. Pairing takes the code ABCD-2345 (any case,
with or without the dash); the snapshot answers with an ETag and 304 like String does. Prints
"listening on <host>:<port>" once it is ready (port 0 picks a free one)."""
import hashlib
import json
import socketserver
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CODE = "ABCD2345"
TOKEN = "fake-token-for-the-simulator"


def make_handler(body):
    etag = '"' + hashlib.sha256(body).hexdigest()[:16] + '"'

    class Hub(BaseHTTPRequestHandler):
        def answer(self, status, payload=b"", headers=()):
            self.send_response(status)
            for name, value in headers:
                self.send_header(name, value)
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def answer_json(self, status, value):
            self.answer(status, json.dumps(value).encode(), [("Content-Type", "application/json")])

        def do_POST(self):
            if self.path != "/v1/pair":
                return self.answer(404)
            length = int(self.headers.get("Content-Length") or 0)
            try:
                ask = json.loads(self.rfile.read(length))
                code = str(ask.get("code", "")).upper().replace("-", "").replace(" ", "")
            except (ValueError, AttributeError):
                return self.answer_json(400, {"error": "Send the code as {\"code\": \"...\", \"name\": \"...\"}."})
            if code != CODE:
                return self.answer_json(403, {"error": "That code isn't right. Check it in String on your PC."})
            self.answer_json(200, {"token": TOKEN, "phone": "phone-1"})

        def do_GET(self):
            if self.path.split("?")[0] != "/v1/snapshot":
                return self.answer(404)
            if self.headers.get("Authorization") != f"Bearer {TOKEN}":
                return self.answer_json(401, {"error": "This phone isn't paired with String."})
            if self.headers.get("If-None-Match") == etag:
                return self.answer(304, headers=[("ETag", etag)])
            self.answer(200, body, [("Content-Type", "application/json"), ("ETag", etag)])

        def log_message(self, format, *args):
            print("fake hub:", format % args, flush=True)

    return Hub


class Server(ThreadingHTTPServer):
    def server_bind(self):
        # HTTPServer would look up this machine's name here, which can take half a minute on a build machine; the
        # name is never used.
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address[:2]


def main(fixture, port):
    with open(fixture, "rb") as f:
        body = f.read()
    server = Server(("127.0.0.1", int(port)), make_handler(body))
    host, port = server.server_address[:2]
    print(f"listening on {host}:{port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
