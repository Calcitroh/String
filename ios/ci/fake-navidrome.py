"""fake-navidrome.py <tones-dir> <port>: a stand-in for Navidrome (its Subsonic API) on the build machine, so the
simulator can sign in and download made-up songs. Loopback only. The login is "listener" / "made-up-password" with
Subsonic's token (md5 of password + salt); anything else is Subsonic error 40. The snapshot fixture's two Navidrome
ids are served: nd0001 is tone.flac, nd0007 is tone.mp3; others are error 70. Only nd0007 advertises a cover. Prints
"listening on <host>:<port>" once it is ready (port 0 picks a free one)."""
import hashlib
import json
import socketserver
import struct
import sys
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

USER = "listener"
PASSWORD = "made-up-password"
SONGS = {"nd0001": ("tone.flac", "audio/flac"), "nd0007": ("tone.mp3", "audio/mpeg")}


def picture(placeholder=False):
    """An invented sleeve with a low sun and two ridges. The server placeholder is a plain grey square."""
    side = 96

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    def pixel(x, y):
        if placeholder:
            return (28, 28, 30)
        if y >= 65 + abs(x - 60) // 4:
            return (12, 28, 36)
        if y >= 42 + abs(x - 23) // 2:
            return (33, 76, 81)
        if (x - 62) ** 2 + (y - 33) ** 2 <= 16 ** 2:
            return (215, 146, 88)
        return (30 + y // 3, 31 + y // 4, 52 + y // 5)

    rows = b"".join(b"\x00" + b"".join(bytes(pixel(x, y)) for x in range(side)) for y in range(side))
    header = struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def subsonic(status, error=None, **fields):
    answer = {"status": status, "version": "1.16.1", **fields}
    if error:
        answer["error"] = {"code": error[0], "message": error[1]}
    return json.dumps({"subsonic-response": answer}).encode()


def make_handler(tones):
    cover = picture()
    placeholder = picture(placeholder=True)

    class Navidrome(BaseHTTPRequestHandler):
        def answer(self, payload, kind, cache=None):
            self.send_response(200)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(payload)))
            if cache:
                self.send_header("Cache-Control", cache)
            self.end_headers()
            self.wfile.write(payload)

        def failed(self, code, message):
            self.answer(subsonic("failed", (code, message)), "application/json")

        def do_GET(self):
            url = urlparse(self.path)
            ask = {k: v[0] for k, v in parse_qs(url.query).items()}
            endpoint = url.path.removeprefix("/rest/").removesuffix(".view")
            if not url.path.startswith("/rest/") or endpoint not in ("ping", "download", "getSong", "getCoverArt"):
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            token = hashlib.md5((PASSWORD + ask.get("s", "")).encode()).hexdigest()
            if ask.get("u") != USER or not ask.get("s") or ask.get("t") != token:
                return self.failed(40, "Wrong username or password")
            if endpoint == "ping":
                return self.answer(subsonic("ok"), "application/json")
            item = ask.get("id", "")
            if endpoint == "getCoverArt":
                if item in ("nd0007", "al-7"):
                    return self.answer(cover, "image/png", "public, no-cache")
                if item == "nd0001":
                    return self.answer(placeholder, "image/png", "no-store")
                return self.failed(70, "Artwork not found")
            song = SONGS.get(item)
            if not song:
                return self.failed(70, "Song not found")
            if endpoint == "getSong":
                info = {"id": item}
                if item == "nd0007":
                    info["coverArt"] = "al-7"
                return self.answer(subsonic("ok", song=info), "application/json")
            # The screenshot script counts these two fixture downloads. Keep all other query fields out of the log.
            print(f"GET /rest/download?id={item}", flush=True)
            self.answer((tones / song[0]).read_bytes(), song[1])

        def log_message(self, format, *args):
            pass

    return Navidrome


class Server(ThreadingHTTPServer):
    def server_bind(self):
        # HTTPServer would look up this machine's name here, which can take half a minute on a build machine; the
        # name is never used.
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address[:2]


def main(tones, port, host="127.0.0.1"):
    server = Server((host, int(port)), make_handler(Path(tones)))
    host, port = server.server_address[:2]
    print(f"listening on {host}:{port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main(*sys.argv[1:4])
