"""check-privacy.py finds the APIs Apple wants a reason for in an app's symbols, and fails when the app's privacy
manifest doesn't declare one."""
import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("check-privacy.py")
spec = importlib.util.spec_from_file_location("check_privacy", SCRIPT)
check_privacy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check_privacy)

CATEGORY = "NSPrivacyAccessedAPICategory"


class Used(unittest.TestCase):
    def test_finds_each_category(self):
        cases = {
            "UserDefaults": ["_$s10Foundation12UserDefaultsC8standardACvgZ", "_OBJC_CLASS_$_NSUserDefaults"],
            "FileTimestamp": ["_stat$INODE64", "_fstat", "_getattrlist", "_NSFileModificationDate"],
            "SystemBootTime": ["_mach_absolute_time"],
            "DiskSpace": ["_statfs", "_NSFileSystemFreeSize"],
            "ActiveKeyboards": ["_$s5UIKit15UITextInputModeC16activeInputModesSayACGvgZ"],
        }
        for name, symbols in cases.items():
            for symbol in symbols:
                self.assertEqual(set(check_privacy.used([symbol])), {CATEGORY + name}, symbol)

    def test_lookalikes_count_for_nothing(self):
        self.assertEqual(check_privacy.used(["_status", "_statistics", "_fstatus", "_mach_timebase_info"]), {})

    def test_reads_declared_categories(self):
        manifest = {"NSPrivacyAccessedAPITypes": [
            {"NSPrivacyAccessedAPIType": CATEGORY + "UserDefaults", "NSPrivacyAccessedAPITypeReasons": ["CA92.1"]},
            {"NSPrivacyAccessedAPIType": CATEGORY + "FileTimestamp", "NSPrivacyAccessedAPITypeReasons": ["C617.1"]},
        ]}
        self.assertEqual(check_privacy.declared(manifest), {CATEGORY + "UserDefaults", CATEGORY + "FileTimestamp"})

    def test_missing_category_fails(self):
        used = check_privacy.used(["_mach_absolute_time", "_fstat"])
        missing = check_privacy.check(used, {CATEGORY + "FileTimestamp"})
        self.assertEqual(missing, {CATEGORY + "SystemBootTime": {"_mach_absolute_time"}})


class Run(unittest.TestCase):
    def test_app_without_manifest_fails(self):
        app = Path(tempfile.mkdtemp()) / "Made.app"
        app.mkdir()
        result = subprocess.run([sys.executable, str(SCRIPT), str(app)], capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("no PrivacyInfo.xcprivacy in the app", result.stdout)


if __name__ == "__main__":
    unittest.main()
