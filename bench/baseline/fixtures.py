"""Write the baseline fixtures into OUT_DIR.

Usage: python3 bench/baseline/fixtures.py SOURCE_TREE OUT_DIR

SOURCE_TREE is a checkout that has tests/stress/perf/generate.py and
desktop/app/bench/pdf_fixtures.py (the GPUI branch has both, and main's
generate.py is the same file). Every file is the same on every machine.
photo-12mp.jpg is a 4000 x 3000 JPEG at quality 90 with smooth gradients,
shapes and sensor-like noise, so it decodes like a camera photo.
"""
import random
import shutil
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

FILES = ["normal-document.docx", "large-document.docx", "normal-sheet.xlsx",
         "normal-deck.pptx", "large-deck.pptx", "normal-notes.md"]


def photo(path):
    w, h = 4000, 3000
    rng = random.Random(12)
    small = Image.new("RGB", (w // 8, h // 8))
    px = small.load()
    for y in range(h // 8):
        for x in range(w // 8):
            px[x, y] = (int(90 + 120 * x / (w / 8)), int(140 - 60 * y / (h / 8)), int(80 + 100 * (x + y) / ((w + h) / 8)))
    img = small.resize((w, h), Image.BICUBIC)
    draw = ImageDraw.Draw(img)
    for _ in range(140):
        x, y, r = rng.randrange(w), rng.randrange(h), rng.randrange(20, 400)
        draw.ellipse((x - r, y - r, x + r, y + r), fill=(rng.randrange(256), rng.randrange(256), rng.randrange(256)))
    img = img.filter(ImageFilter.GaussianBlur(6))
    noise = Image.effect_noise((w, h), 18).convert("RGB")
    img = Image.blend(img, noise, 0.12)
    img.save(path, quality=90)


def main():
    src, out = Path(sys.argv[1]), Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    subprocess.run([sys.executable, src / "tests/stress/perf/generate.py"], check=True, stdout=subprocess.DEVNULL)
    for name in FILES:
        shutil.copyfile(src / "tests/stress/perf/generated" / name, out / name)
    subprocess.run([sys.executable, src / "desktop/app/bench/pdf_fixtures.py", out], check=True, stdout=subprocess.DEVNULL)
    if not (out / "photo-12mp.jpg").exists():
        photo(out / "photo-12mp.jpg")


if __name__ == "__main__":
    main()
