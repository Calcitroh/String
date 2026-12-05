"""testflight.sh stops a signed run with a secret missing before it does anything, naming only the missing secrets."""
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("testflight.sh")
SECRETS = ["ASC_KEY", "ASC_KEY_ID", "ASC_ISSUER_ID", "APPLE_TEAM_ID", "STRING_BUNDLE_ID", "SIGNER_NAME"]


def run(**given):
    # Run from an empty folder: had the script gone on, it would have found no ios/ folder to write into.
    folder = tempfile.mkdtemp()
    env = {key: value for key, value in os.environ.items() if key not in SECRETS}
    env.update(SHIP="true", BUILD_NUMBER="7", RUNNER_TEMP=folder, **given)
    result = subprocess.run(["bash", str(SCRIPT)], cwd=folder, env=env, capture_output=True, text=True)
    return result, Path(folder)


class MissingSecrets(unittest.TestCase):
    def test_every_secret_is_needed(self):
        result, folder = run()
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, "Missing secrets: " + " ".join(SECRETS) + "\n")
        self.assertEqual(list(folder.iterdir()), [])

    def test_names_only_the_missing_one(self):
        result, _ = run(ASC_KEY="made-up key", ASC_KEY_ID="KEY1234567", ASC_ISSUER_ID="made-up-issuer",
                        APPLE_TEAM_ID="AB12CD34EF", STRING_BUNDLE_ID="app.example.made.up", SIGNER_NAME=" ")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, "Missing secrets: SIGNER_NAME\n")
        for value in ["made-up key", "KEY1234567", "AB12CD34EF", "app.example.made.up"]:
            self.assertNotIn(value, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
