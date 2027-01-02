#!/usr/bin/env -S uv run --script --locked
# /// script
# requires-python = ">=3.12"
# dependencies = ["pillow==12.0.0", "matplotlib==3.10.7"]
# [tool.uv]
# exclude-newer = "7 days"
# ///
"""Draw the test images in crates/ocrworks/tests/data: made-up lines of text, once straight on white, once tilted
on a grey, uneven background, once on a page the size of a photo and once turned on its side, and a few with accents,
in Pillow's built-in font (Aileron, CC0), those with accents in DejaVu Sans (free, as matplotlib ships it). Run it
again only to change them."""
import random
import sys
from pathlib import Path

import matplotlib
from PIL import Image, ImageDraw, ImageFilter, ImageFont

LINES = [
    "Open daily 9 am to 5 pm",
    "Fresh bread and coffee",
    "Call 555-0142 for orders",
    "12 Harbor Street, Suite 4",
]
ACCENTS = [
    "Crème brûlée à la carte",
    "Größe über Höhe, 12 €",
    "El niño comió jalapeños",
    "Łódź, święto, żółw",
]
out = Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).parent.parent / "crates/ocrworks/tests/data")
font = ImageFont.load_default(size=40)


accented = ImageFont.truetype(Path(matplotlib.get_data_path()) / "fonts/ttf/DejaVuSans.ttf", 34)


def card(background, lines=LINES, font=font):
    img = Image.new("RGB", (760, 330), background)
    draw = ImageDraw.Draw(img)
    for i, line in enumerate(lines):
        draw.text((40, 30 + i * 72), line, fill=(20, 20, 20), font=font)
    return img


# The size of a photo, larger than the detection network is given.
page = Image.new("RGB", (3000, 4000), "white")
for i, line in enumerate(LINES):
    ImageDraw.Draw(page).text((300, 400 + i * 120), line, fill=(20, 20, 20), font=ImageFont.load_default(size=60))
page.convert("L").save(out / "large.png", optimize=True)

card("white").save(out / "straight.png", optimize=True)
card("white").transpose(Image.Transpose.ROTATE_270).convert("L").save(out / "sideways.png", optimize=True)
card("white", ACCENTS, accented).convert("L").save(out / "accents.png", optimize=True)

rng = random.Random(7)
noisy = card((205, 200, 190))
px = noisy.load()
for y in range(noisy.height):
    for x in range(noisy.width):
        n = rng.randint(-18, 18) - x // 60
        r, g, b = px[x, y]
        px[x, y] = (max(0, min(255, r + n)), max(0, min(255, g + n)), max(0, min(255, b + n)))
tilted = noisy.rotate(4, resample=Image.BICUBIC, expand=True, fillcolor=(190, 185, 175))
tilted.filter(ImageFilter.GaussianBlur(0.7)).convert("RGB").save(out / "tilted.jpg", quality=80)
