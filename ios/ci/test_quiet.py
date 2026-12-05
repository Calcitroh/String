"""quiet.py keeps a signing tool's output off the public log: it blanks certificate names, the team, e-mail addresses
and the secrets, and shows only problem lines. The name and team here are made up."""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import quiet  # noqa: E402

SCRIPT = Path(__file__).with_name("quiet.py")
NAME = "Jane Q Example"
TEAM = "AB12CD34EF"
ENV = {"APPLE_TEAM_ID": TEAM, "SIGNER_NAME": NAME}


def run(code, env=None):
    log = Path(tempfile.mkdtemp()) / "raw.log"
    result = subprocess.run(
        [sys.executable, str(SCRIPT), "--log", str(log), "--done", "Archived build 7", "--",
         sys.executable, "-c", code],
        capture_output=True, text=True, env={**os.environ, **(env or {})})
    return result, log


class Blank(unittest.TestCase):
    def secrets(self):
        return quiet.secrets_from(ENV)

    def test_blanks_each_signing_identity(self):
        for identity in [
            f"Apple Distribution: {NAME} ({TEAM})",
            f"Apple Development: Created via API ({TEAM})",
            f"iPhone Distribution: {NAME}",
            f"iPhone Developer: {NAME} ({TEAM})",
            f"Developer ID Application: {NAME} ({TEAM})",
        ]:
            line = quiet.blank(f'Signing Identity:     "{identity}"', [])
            for word in ["Jane", "Example", TEAM]:
                self.assertNotIn(word, line, identity)
            self.assertTrue(line.startswith("Signing Identity:"), line)

    def test_blanks_json_escaped(self):
        line = quiet.blank('{"identity":"\\"Apple Distribution: ' + NAME + ' (' + TEAM + ')\\""}', [])
        self.assertNotIn("Jane", line)
        self.assertNotIn(TEAM, line)

    def test_blanks_team_id_anywhere(self):
        line = quiet.blank(f"team {TEAM}.app.string", self.secrets())
        self.assertNotIn(TEAM, line)

    def test_blanks_email(self):
        line = quiet.blank("account jane.example@icloud.com was rejected", [])
        self.assertNotIn("@icloud", line)
        self.assertNotIn("jane.example", line)

    def test_blanks_signer_name_and_its_words(self):
        secrets = self.secrets()
        for text in ["by jane q example", "JANE signed", "Example Team"]:
            line = quiet.blank(text, secrets)
            self.assertNotIn("jane", line.lower(), text)
            self.assertNotIn("example", line.lower(), text)
        line = quiet.blank("Questions about examples", secrets)
        self.assertEqual(line, "Questions about examples")

    def test_blanks_escaped_accented_name(self):
        # How Xcode prints a nested error: quotes as \" and letters outside ASCII as \U00e9.
        line = quiet.blank('Error Domain=X "\\"Apple Distribution: Jos\\U00e9 Garc\\U00eda (' + TEAM + ')\\""', [])
        for part in ["Jos", "Garc", TEAM]:
            self.assertNotIn(part, line)

    def test_blanks_signer_name_in_any_form(self):
        import unicodedata
        secrets = quiet.secrets_from({"SIGNER_NAME": "José García"})
        for text in [
            "team José García",
            "team " + unicodedata.normalize("NFD", "José García"),
            'team \\"Jos\\U00e9 Garc\\U00eda\\"',
            '{"team":"Jos\\u00e9 Garc\\u00eda"}',
        ]:
            line = quiet.blank(text, secrets)
            self.assertNotIn("Jos", line, text)
            self.assertNotIn("Garc", line, text)

    def test_blanks_names_with_apostrophes(self):
        line = quiet.blank(f"Signing Identity: \"Apple Distribution: Jane O'Brien ({TEAM})\"", [])
        self.assertNotIn("Brien", line)

    def test_blanks_identity_in_any_case(self):
        self.assertNotIn("Jane", quiet.blank("error: apple distribution: Jane Example", []))

    def test_blanks_two_letter_name_words(self):
        line = quiet.blank("team Li signed", quiet.secrets_from({"SIGNER_NAME": "Li Wu Example"}))
        self.assertNotIn("Li", line)

    def test_report_keeps_only_problem_lines(self):
        lines = [
            "Build succeeded",
            f"error: Provisioning profile doesn't include signing certificate \"Apple Development: {NAME}\"",
            "warning: x",
            "** EXPORT FAILED **",
            "Error Domain=IDEDistribution Code=1",
        ]
        kept = quiet.report(lines, self.secrets())
        self.assertEqual(len(kept), 4)
        self.assertNotIn("Build succeeded", kept)
        self.assertFalse(any("Jane" in line for line in kept), kept)
        many = [f"error: number {n}" for n in range(100)]
        self.assertEqual(quiet.report(many, []), many[-40:])


class Run(unittest.TestCase):
    def test_command_failure_prints_blanked_errors(self):
        code = (
            "import sys\n"
            f"print('Signing Identity: \"Apple Distribution: {NAME} ({TEAM})\"')\n"
            f"sys.stderr.write('error: no signing certificate for {NAME}\\n')\n"
            "sys.exit(3)\n")
        result, log = run(code, ENV)
        self.assertEqual(result.returncode, 3)
        shown = result.stdout + result.stderr
        self.assertNotIn("Jane", shown)
        self.assertNotIn(TEAM, shown)
        self.assertIn("error:", shown)
        self.assertIn(NAME, log.read_text())

    def test_an_escaped_emoji_keeps_the_report_readable(self):
        # JSON writes an emoji as two escaped halves, which can't be printed on their own.
        code = "import sys\nprint('error: upload refused \\\\ud83d\\\\ude00 here')\nsys.exit(5)\n"
        result, _ = run(code, {**ENV, "PYTHONIOENCODING": "utf-8"})
        self.assertEqual(result.returncode, 5, result.stderr)
        self.assertIn("upload refused", result.stdout)

    def test_command_success_prints_done_only(self):
        result, _ = run(f"print('Apple Distribution: {NAME} ({TEAM})')", ENV)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "Archived build 7\n")
        self.assertEqual(result.stderr, "")


if __name__ == "__main__":
    unittest.main()
