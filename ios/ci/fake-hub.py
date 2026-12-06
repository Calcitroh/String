"""fake-hub.py <snapshot.json> <port> [--changes <file>] [--hold-changes]: a stand-in for String's phone link
(phone_link/serve.rs) on the build machine, so the simulator can pair, fetch a made-up library and send its changes.
Loopback only. Pairing takes the code ABCD-2345 (any case, with or without the dash); the snapshot answers with an
ETag and 304 like String does. Each batch of changes is added to <file> as one JSON line and answered as dealt with,
or with --hold-changes as by a String whose switch for the phone's changes is off (the phone keeps them). Prints
"listening on <host>:<port>" once it is ready (port 0 picks a free one)."""
import argparse
import hashlib
import json
import socketserver
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CODE = "ABCD2345"
TOKEN = "fake-token-for-the-simulator"
MOST = 1024 * 1024


def make_handler(body, changes_file=None, hold=False):
    etag = '"' + hashlib.sha256(body).hexdigest()[:16] + '"'
    snapshot = json.loads(body)
    songs = {song["id"]: song for song in snapshot["songs"]}
    applied = {}
    lock = threading.Lock()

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
            if self.path == "/v1/lyrics":
                return self.lyrics()
            if self.path == "/v1/changes":
                return self.changes()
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

        def lyrics(self):
            if self.headers.get("Authorization") != f"Bearer {TOKEN}":
                return self.answer(401)
            length = int(self.headers.get("Content-Length") or 0)
            if length > 256 * 1024:
                return self.answer(413)
            try:
                ask = json.loads(self.rfile.read(length))
                if not isinstance(ask["localOnly"], bool) or not isinstance(ask["song"], str):
                    return self.answer(400)
                song = songs.get(ask["song"])
            except (KeyError, TypeError, ValueError):
                return self.answer(400)
            if song is None:
                return self.answer(404)
            lines = []
            if song.get("navidrome") == "nd0007":
                lines = [{"t": t, "text": text} for t, text in [
                    (0, "A window wakes across the bay"),
                    (5, "The last boat turns for home"),
                    (10, "I count the lights along the water"),
                    (15, "One by one they drift away"),
                    (20, "A silver wake behind us"),
                    (25, "A little further out to sea"),
                ]]
            reply = {"status": "synced" if lines else "none", "lines": lines,
                     "shift": snapshot["lyricsShift"].get(song["id"], 0)}
            if lines:
                # String on the PC sends the translation it made of these words, one per line.
                reply["tr"] = ["Una ventana despierta al otro lado de la bahía", "La última barca vuelve a casa",
                               "Cuento las luces sobre el agua", "Una a una se alejan",
                               "Una estela plateada detrás de nosotros", "Un poco más mar adentro"]
            self.answer_json(200, reply)

        def changes(self):
            if self.headers.get("Authorization") != f"Bearer {TOKEN}":
                return self.answer_json(401, {"error": "This phone isn't paired with String."})
            length = int(self.headers.get("Content-Length") or 0)
            if length > MOST:
                return self.answer_json(413, {"error": "Too many changes at once."})
            try:
                batch = json.loads(self.rfile.read(length))
                device = batch["device"]
                seqs = [int(change["seq"]) for change in batch["changes"]]
                if not isinstance(device, str):
                    raise TypeError
            except (ValueError, TypeError, KeyError):
                return self.answer_json(400, {"error": "Send the changes as {\"device\": ..., \"changes\": [...]}."})
            with lock:
                if changes_file:
                    with open(changes_file, "a", encoding="utf-8") as f:
                        f.write(json.dumps(batch) + "\n")
                if hold:
                    return self.answer_json(200, {"applied": applied.get(device, 0), "waiting": True, "skipped": []})
                applied[device] = max([applied.get(device, 0), *seqs])
                done = applied[device]
            self.answer_json(200, {"applied": done, "waiting": False, "skipped": []})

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


def main():
    parser = argparse.ArgumentParser(description="A stand-in for String's phone link.")
    parser.add_argument("snapshot")
    parser.add_argument("port", type=int)
    parser.add_argument("--changes", help="file each batch of the phone's changes is added to, one JSON line each")
    parser.add_argument("--hold-changes", action="store_true", help="answer as a String not taking changes yet")
    parser.add_argument("--host", default="127.0.0.1", help="the address to listen on")
    args = parser.parse_args()
    with open(args.snapshot, "rb") as f:
        body = f.read()
    server = Server((args.host, args.port), make_handler(body, args.changes, args.hold_changes))
    host, port = server.server_address[:2]
    print(f"listening on {host}:{port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
