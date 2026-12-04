"""Checks fake-hub.py answers like String's phone link (phone_link/serve.rs): pairing, the snapshot with its ETag,
304, and the refusals. Run: python ios/ci/test_fake_hub.py"""
import json
import subprocess
import sys
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURE = HERE.parent / "StringTests" / "Fixtures" / "snapshot-v1.json"


class FakeHubTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        start = time.monotonic()
        cls.hub = subprocess.Popen(
            [sys.executable, str(HERE / "fake-hub.py"), str(FIXTURE), "0"],
            stdout=subprocess.PIPE, text=True)
        line = cls.hub.stdout.readline()
        cls.ready_after = time.monotonic() - start
        cls.base = "http://" + line.split("listening on ", 1)[1].strip()

    @classmethod
    def tearDownClass(cls):
        cls.hub.terminate()
        cls.hub.wait(5)
        cls.hub.stdout.close()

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
        self.assertEqual(status, 200)
        return json.loads(body)["token"]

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


if __name__ == "__main__":
    unittest.main()
