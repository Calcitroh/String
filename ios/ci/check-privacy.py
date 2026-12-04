"""check-privacy.py APP: fails if the built app uses an API Apple wants a reason for (its "required reason" APIs) that
the app's privacy manifest (PrivacyInfo.xcprivacy) doesn't declare. App Store Connect refuses such an upload, so a
dependency that starts using one fails here first. Reads the symbols the app's code imports, with `xcrun nm -u`: the
executable and, in a debug build for the simulator, the dylib holding the code."""
import plistlib
import re
import subprocess
import sys
from pathlib import Path

CATEGORY = "NSPrivacyAccessedAPICategory"
# C functions, matched whole (an optional $INODE64 is the 64-bit variant's name).
FUNCTIONS = {
    "FileTimestamp": ["stat", "fstat", "fstatat", "lstat", "getattrlist", "getattrlistbulk", "fgetattrlist",
                      "getattrlistat"],
    "DiskSpace": ["statfs", "statvfs", "fstatfs", "fstatvfs"],
    "SystemBootTime": ["mach_absolute_time"],
}
# Foundation and UIKit names, matched anywhere in a symbol (Swift's names are mangled around them).
NAMES = {
    "UserDefaults": ["UserDefaults"],
    "FileTimestamp": ["ModificationDate", "modificationDate", "CreationDate", "creationDate"],
    "SystemBootTime": ["systemUptime"],
    "DiskSpace": ["NSFileSystemFreeSize", "NSFileSystemSize", "VolumeAvailableCapacity", "volumeAvailableCapacity",
                  "VolumeTotalCapacity", "volumeTotalCapacity"],
    "ActiveKeyboards": ["activeInputModes"],
}
WHOLE = {
    name: re.compile(r"_(?:" + "|".join(map(re.escape, functions)) + r")(?:\$INODE64)?")
    for name, functions in FUNCTIONS.items()
}


def used(symbols):
    """Each required-reason category the symbols use, with the symbols that use it."""
    found = {}
    for symbol in symbols:
        symbol = symbol.strip()
        for name, pattern in WHOLE.items():
            if pattern.fullmatch(symbol):
                found.setdefault(CATEGORY + name, set()).add(symbol)
        for name, parts in NAMES.items():
            if any(part in symbol for part in parts):
                found.setdefault(CATEGORY + name, set()).add(symbol)
    return found


def declared(manifest):
    return {entry.get("NSPrivacyAccessedAPIType") for entry in manifest.get("NSPrivacyAccessedAPITypes", [])}


def check(found, declared_categories):
    """The categories used but not declared, with their symbols."""
    return {name: symbols for name, symbols in found.items() if name not in declared_categories}


def symbols_of(app):
    with open(app / "Info.plist", "rb") as file:
        executable = plistlib.load(file)["CFBundleExecutable"]
    binaries = [app / executable] + sorted(app.glob("*.dylib"))
    out = []
    for binary in binaries:
        result = subprocess.run(["xcrun", "nm", "-u", str(binary)], capture_output=True, text=True, check=True)
        out += result.stdout.splitlines()
    return out


def short(names):
    return ", ".join(sorted(name.removeprefix(CATEGORY) for name in names)) or "nothing"


def main(app):
    manifest_file = app / "PrivacyInfo.xcprivacy"
    if not manifest_file.is_file():
        print("no PrivacyInfo.xcprivacy in the app")
        return 1
    with open(manifest_file, "rb") as file:
        have = declared(plistlib.load(file))
    found = used(symbols_of(app))
    missing = check(found, have)
    for name, symbols in sorted(missing.items()):
        print(f"not declared: {name} ({', '.join(sorted(symbols))})")
    if missing:
        return 1
    print(f"privacy manifest covers: {short(found)}")
    unused = have - set(found)
    if unused:
        print(f"declared, not used by this build: {short(unused)}")
    return 0


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1])))
