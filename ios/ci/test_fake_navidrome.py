"""Checks fake-navidrome.py answers as Navidrome's Subsonic API does: token login, the two made-up songs, a cover,
and the refusals. Run: python ios/ci/test_fake_navidrome.py"""
import hashlib
import json
import secrets
import subprocess
import sys
import time
import unittest
import urllib.request
from pathlib import Path
from urllib.parse import urlencode

HERE = Path(__file__).resolve().parent
TONES = HERE.parent / "StringTests" / "Fixtures" / "tones"


class FakeNavidromeTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        start = time.monotonic()
        cls.navidrome = subprocess.Popen(
            [sys.executable, str(HERE / "fake-navidrome.py"), str(TONES), "0"], stdout=subprocess.PIPE, text=True)
        line = cls.navidrome.stdout.readline()
        cls.ready_after = time.monotonic() - start
        cls.base = "http://" + line.split("listening on ", 1)[1].strip()

    @classmethod
    def tearDownClass(cls):
        cls.navidrome.terminate()
        cls.navidrome.wait(5)
        cls.navidrome.stdout.close()

    def call(self, endpoint, password="made-up-password", user="listener", **extra):
        salt = secrets.token_hex(6)
        token = hashlib.md5((password + salt).encode()).hexdigest()
        ask = {"u": user, "t": token, "s": salt, "v": "1.16.1", "c": "String", "f": "json", **extra}
        with urllib.request.urlopen(f"{self.base}/rest/{endpoint}?{urlencode(ask)}", timeout=5) as response:
            return response.headers, response.read()

    def subsonic(self, body):
        return json.loads(body)["subsonic-response"]

    def test_it_is_ready_within_seconds(self):
        self.assertLess(self.ready_after, 5)

    def test_the_login_is_taken(self):
        headers, body = self.call("ping")
        self.assertEqual(headers["Content-Type"], "application/json")
        self.assertEqual(self.subsonic(body)["status"], "ok")

    def test_a_wrong_password_is_error_40(self):
        _, body = self.call("ping", password="not-it")
        self.assertEqual(self.subsonic(body)["error"]["code"], 40)
        _, body = self.call("ping", user="someone-else")
        self.assertEqual(self.subsonic(body)["error"]["code"], 40)

    def test_the_songs_are_the_tones_unchanged(self):
        headers, body = self.call("download", id="nd0001")
        self.assertEqual((headers["Content-Type"], body), ("audio/flac", (TONES / "tone.flac").read_bytes()))
        headers, body = self.call("download.view", id="nd0007")
        self.assertEqual((headers["Content-Type"], body), ("audio/mpeg", (TONES / "tone.mp3").read_bytes()))

    def test_an_unknown_song_is_error_70(self):
        _, body = self.call("download", id="nd9999")
        self.assertEqual(self.subsonic(body)["error"]["code"], 70)

    def test_the_song_advertises_its_own_cover_id(self):
        _, song = self.call("getSong", id="nd0007")
        info = self.subsonic(song)["song"]
        self.assertEqual(info["id"], "nd0007")
        headers, body = self.call("getCoverArt", id=info["coverArt"], size="600")
        self.assertEqual(headers["Content-Type"], "image/png")
        self.assertNotIn("no-store", headers["Cache-Control"])
        self.assertTrue(body.startswith(b"\x89PNG\r\n\x1a\n"))

    def test_an_album_without_art_omits_it_and_serves_a_distinct_placeholder(self):
        _, song = self.call("getSong", id="nd0001")
        self.assertNotIn("coverArt", self.subsonic(song)["song"])
        headers, placeholder = self.call("getCoverArt", id="nd0001", size="600")
        self.assertEqual(headers["Content-Type"], "image/png")
        self.assertEqual(headers["Cache-Control"], "no-store")
        self.assertTrue(placeholder.startswith(b"\x89PNG\r\n\x1a\n"))
        _, real = self.call("getCoverArt", id="al-7", size="600")
        self.assertNotEqual(placeholder, real)

    def test_refused_metadata_is_a_failure(self):
        _, body = self.call("getSong", id="nd0007", password="incorrect")
        self.assertEqual(self.subsonic(body)["error"]["code"], 40)
        _, body = self.call("getSong", id="nd9999")
        self.assertEqual(self.subsonic(body)["error"]["code"], 70)


if __name__ == "__main__":
    unittest.main()
