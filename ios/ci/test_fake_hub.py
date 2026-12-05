"""Checks fake-hub.py answers like String's phone link (phone_link/serve.rs): pairing, the snapshot with its ETag,
304, the refusals, and the phone's changes. Run: python ios/ci/test_fake_hub.py"""
import json
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURE = HERE.parent / "StringTests" / "Fixtures" / "snapshot-v1.json"


class Hub:
    """A fake hub on a free port, started with `extra` arguments."""

    def __init__(self, *extra):
        start = time.monotonic()
        self.process = subprocess.Popen(
            [sys.executable, str(HERE / "fake-hub.py"), str(FIXTURE), "0", *extra],
            stdout=subprocess.PIPE, text=True)
        line = self.process.stdout.readline()
        self.ready_after = time.monotonic() - start
        self.base = "http://" + line.split("listening on ", 1)[1].strip()

    def stop(self):
        self.process.terminate()
        self.process.wait(5)
        self.process.stdout.close()

    def call(self, method, path, body=None, headers=None):
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(self.base + path, data=data, method=method, headers=headers or {})
        try:
            with urllib.request.urlopen(request, timeout=5) as response:
                return response.status, dict(response.headers), response.read()
        except urllib.error.HTTPError as e:
            return e.code, dict(e.headers), e.read()

    def pair(self):
        status, _, body = self.call("POST", "/v1/pair", {"code": "abcd-2345", "name": "iPhone"})
        assert status == 200, status
        return json.loads(body)["token"]


class FakeHubTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.hub = Hub()
        cls.ready_after = cls.hub.ready_after

    @classmethod
    def tearDownClass(cls):
        cls.hub.stop()

    def call(self, method, path, body=None, headers=None):
        return self.hub.call(method, path, body, headers)

    def pair(self):
        return self.hub.pair()

    def test_it_is_ready_within_seconds(self):
        # The screenshots wait for it; Python's HTTPServer looks up the machine's name as it starts, which took over
        # ten seconds on GitHub's Macs.
        self.assertLess(self.ready_after, 5)

    def test_pairing_hands_out_a_token(self):
        self.assertTrue(self.pair())

    def test_a_wrong_code_is_refused_in_words(self):
        status, _, body = self.call("POST", "/v1/pair", {"code": "ZZZZ-9999", "name": "iPhone"})
        self.assertEqual(status, 403)
        self.assertIn("error", json.loads(body))

    def test_snapshot_with_etag_then_304(self):
        token = self.pair()
        status, headers, body = self.call("GET", "/v1/snapshot", headers={"Authorization": f"Bearer {token}"})
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body), json.loads(FIXTURE.read_bytes()))
        etag = headers["ETag"]
        self.assertRegex(etag, r'^"[0-9a-f]{16}"$')
        status, _, _ = self.call("GET", "/v1/snapshot",
                                 headers={"Authorization": f"Bearer {token}", "If-None-Match": etag})
        self.assertEqual(status, 304)

    def test_no_token_no_library(self):
        self.assertEqual(self.call("GET", "/v1/snapshot")[0], 401)
        self.assertEqual(self.call("GET", "/v1/snapshot", headers={"Authorization": "Bearer made-up"})[0], 401)

    def test_anything_else_is_not_found(self):
        self.assertEqual(self.call("GET", "/v2/x")[0], 404)

    def test_paired_lyrics_and_confirmed_miss(self):
        songs = json.loads(FIXTURE.read_bytes())["songs"]
        song_id = next(s["id"] for s in songs if s["navidrome"] == "nd0007")
        ask = {"song": song_id, "localOnly": True}
        auth = {"Authorization": f"Bearer {self.pair()}"}
        self.assertEqual(self.call("POST", "/v1/lyrics", ask)[0], 401)
        status, _, body = self.call("POST", "/v1/lyrics", ask, auth)
        self.assertEqual(status, 200)
        reply = json.loads(body)
        self.assertEqual(reply["status"], "synced")
        self.assertEqual(reply["lines"][2]["t"], 10)
        ask = {"song": next(s["id"] for s in songs if s["navidrome"] == "nd0001"), "localOnly": False}
        self.assertEqual(json.loads(self.call("POST", "/v1/lyrics", ask, auth)[2]),
                         {"status": "none", "lines": [], "shift": 0})
        self.assertEqual(self.call("POST", "/v1/lyrics", {**ask, "song": "unknown"}, auth)[0], 404)
        self.assertEqual(self.call("POST", "/v1/lyrics", {"song": song_id}, auth)[0], 400)


class FakeHubChangesTest(unittest.TestCase):
    """The phone's changes: logged one batch a line for the screenshot run to check, and dealt with, or held as by a
    String whose switch for them is off."""

    BATCH = {
        "device": "dev-1",
        "changes": [
            {"seq": 1, "at": 1764849600000, "kind": "like", "song": "s1"},
            {"seq": 2, "at": 1764849601000, "kind": "newPlaylist", "playlist": "00000000000000a1", "name": "Road trip"},
        ],
    }

    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())
        self.log = self.folder / "changes.jsonl"
        self.hubs = []

    def tearDown(self):
        for hub in self.hubs:
            hub.stop()
        shutil.rmtree(self.folder)

    def hub(self, *extra):
        hub = Hub("--changes", str(self.log), *extra)
        self.hubs.append(hub)
        return hub

    def test_changes_are_logged(self):
        hub = self.hub()
        auth = {"Authorization": f"Bearer {hub.pair()}"}
        status, _, body = hub.call("POST", "/v1/changes", self.BATCH, auth)
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body), {"applied": 2, "waiting": False, "skipped": []})
        self.assertEqual([json.loads(line) for line in self.log.read_text().splitlines()], [self.BATCH])
        # Sent again because the answer was lost: still dealt with up to 2.
        self.assertEqual(json.loads(hub.call("POST", "/v1/changes", self.BATCH, auth)[2])["applied"], 2)
        self.assertEqual(hub.call("POST", "/v1/changes", self.BATCH)[0], 401)
        self.assertEqual(hub.call("POST", "/v1/changes", ["not", "a", "batch"], auth)[0], 400)

    def test_held_changes_wait(self):
        hub = self.hub("--hold-changes")
        auth = {"Authorization": f"Bearer {hub.pair()}"}
        status, _, body = hub.call("POST", "/v1/changes", self.BATCH, auth)
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body), {"applied": 0, "waiting": True, "skipped": []})
        # Held changes are logged too: the screenshot run checks what the phone sent while they stay on it.
        self.assertEqual([json.loads(line) for line in self.log.read_text().splitlines()], [self.BATCH])


if __name__ == "__main__":
    unittest.main()
