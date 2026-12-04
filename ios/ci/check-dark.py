"""check-dark.py <dir>: every screenshot must be dark. For each .png: the mean brightness (Rec. 709) at most 40 of 255,
and at most 4% of pixels at 200 or brighter. One line per file; exits 1 if any fails."""
import sys
from pathlib import Path

from PIL import Image

MEAN_MAX = 40
BRIGHT = 200
BRIGHT_SHARE_MAX = 0.04


def brightness(path):
    luma = Image.open(path).convert("RGB").convert(
        "L", (0.2126, 0.7152, 0.0722, 0, 0.2126, 0.7152, 0.0722, 0, 0.2126, 0.7152, 0.0722, 0)
    )
    counts = luma.histogram()
    total = sum(counts)
    mean = sum(level * n for level, n in enumerate(counts)) / total
    bright = sum(counts[BRIGHT:]) / total
    return mean, bright


def main(folder):
    shots = sorted(Path(folder).glob("*.png"))
    if not shots:
        print(f"no screenshots in {folder}")
        return 1
    failed = 0
    for shot in shots:
        mean, bright = brightness(shot)
        ok = mean <= MEAN_MAX and bright <= BRIGHT_SHARE_MAX
        failed += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {shot.name}: mean {mean:.1f}, {bright * 100:.1f}% bright")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
