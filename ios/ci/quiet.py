"""quiet.py --log FILE --done TEXT -- COMMAND...: runs a signing or upload command with all its output in FILE, on
the build machine only. The repository is public, so its workflow logs are too, and Apple's tools print the name on
the signing certificate, which is the membership holder's legal name. On success this prints TEXT alone; on failure,
the error and warning lines with certificate names, the team, e-mail addresses and the secrets blanked. The exit code
is the command's."""
import argparse
import os
import re
import subprocess
import sys
import unicodedata

# A certificate's name: its kind, then a colon and the holder's name (with the team in brackets), up to a quote, a
# backslash (a quote escaped in JSON) or the end of the line. An apostrophe can be part of a name.
IDENTITY = re.compile(
    r"(?:(?:Apple|iPhone|Mac) (?:Distribution|Development|Developer)|Developer ID (?:Application|Installer))"
    r":[^\"\\\n]*", re.IGNORECASE)
# How Xcode's nested errors and JSON write a letter outside ASCII: a backslash, u or U, and four hex digits.
ESCAPED = re.compile(r"\\[uU]([0-9a-fA-F]{4})")
TEAM = re.compile(r"\([A-Z0-9]{10}\)")
EMAIL = re.compile(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+")
PROBLEM = re.compile(r"error:|warning:|FAILED \*\*|Error Domain", re.IGNORECASE)
SECRET_NAMES = ["APPLE_TEAM_ID", "ASC_KEY_ID", "ASC_ISSUER_ID", "STRING_BUNDLE_ID", "SIGNER_NAME"]
SHOWN = 40


def secrets_from(env):
    """The values to blank: each secret that is set, and each word of two letters or more in the signer's name."""
    found = [plain(env[name]).strip() for name in SECRET_NAMES if env.get(name, "").strip()]
    name = plain(env.get("SIGNER_NAME", ""))
    found += [word for word in re.findall(r"[^\W\d_]+", name) if len(word) >= 2]
    return sorted(set(found), key=len, reverse=True)


def plain(text):
    """Escaped letters written out and accents composed, so a name matches however a tool spelled it."""
    return unicodedata.normalize("NFC", ESCAPED.sub(lambda match: chr(int(match.group(1), 16)), text))


def blank(line, secrets):
    line = plain(line)
    line = IDENTITY.sub("<signing identity>", line)
    line = TEAM.sub("(<team>)", line)
    line = EMAIL.sub("<e-mail>", line)
    for secret in secrets:
        words = r"\s+".join(re.escape(part) for part in secret.split())
        # Not inside a longer word in any alphabet, though an underscore may touch it (AuthKey_<key id>.p8).
        line = re.sub(rf"(?<![^\W_]){words}(?![^\W_])", "<hidden>", line, flags=re.IGNORECASE)
    return line


def report(lines, secrets):
    """The problem lines, blanked: the last few, as the first errors usually explain the rest."""
    kept = [blank(line.rstrip("\n"), secrets) for line in lines if PROBLEM.search(line)]
    return kept[-SHOWN:]


def main():
    # A character that can't be printed (half of an escaped emoji) is shown escaped, never stops the report.
    sys.stdout.reconfigure(errors="backslashreplace")
    parser = argparse.ArgumentParser()
    parser.add_argument("--log", required=True)
    parser.add_argument("--done", required=True)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    command = args.command[1:] if args.command[:1] == ["--"] else args.command
    if not command:
        parser.error("no command")
    with open(args.log, "w", encoding="utf-8") as log:
        try:
            code = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT).returncode
        except OSError:
            code = 127
            log.write(f"error: could not run {os.path.basename(command[0])}\n")
    if code == 0:
        print(args.done)
        return 0
    secrets = secrets_from(os.environ)
    with open(args.log, encoding="utf-8", errors="replace") as log:
        lines = report(log.readlines(), secrets)
    for line in lines or [f"error: {os.path.basename(command[0])} failed with no error lines"]:
        print(line)
    print("(full log kept on the build machine only)")
    return code


if __name__ == "__main__":
    sys.exit(main())
