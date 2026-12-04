"""check-dark.py passes a near-black screen and fails a bright patch or a light grey one."""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from PIL import Image

SCRIPT = Path(__file__).with_name("check-dark.py")


def run(folder):
    return subprocess.run([sys.executable, str(SCRIPT), str(folder)], capture_output=True, text=True)


class CheckDark(unittest.TestCase):
    def shot(self, image):
        folder = Path(tempfile.mkdtemp())
        image.save(folder / "shot.png")
        return folder

    def test_near_black_passes(self):
        result = run(self.shot(Image.new("RGB", (100, 100), (6, 6, 7))))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("shot.png", result.stdout)

    def test_white_square_fails(self):
        im = Image.new("RGB", (100, 100), (6, 6, 7))
        im.paste((255, 255, 255), (0, 0, 30, 30))
        result = run(self.shot(im))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("shot.png", result.stdout)

    def test_mid_grey_fails(self):
        result = run(self.shot(Image.new("RGB", (100, 100), (70, 70, 70))))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
