#!/usr/bin/env python3
"""Generate the piiscan shield-mascot application icons.

Requires Pillow. On macOS, iconutil is used for a multi-resolution ICNS;
Pillow's ICNS writer is a fallback on other platforms.
"""
from pathlib import Path
import shutil
import subprocess
import tempfile

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "crates" / "app" / "icons"
SIZE = 1024


def background() -> Image.Image:
    image = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    paint = Image.new("RGBA", (SIZE, SIZE))
    draw = ImageDraw.Draw(paint)
    top = (15, 45, 68)
    bottom = (13, 116, 110)
    for y in range(SIZE):
        t = y / (SIZE - 1)
        color = tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,)
        draw.line((0, y, SIZE, y), fill=color)
    mask = Image.new("L", (SIZE, SIZE), 0)
    ImageDraw.Draw(mask).rounded_rectangle((24, 24, 1000, 1000), radius=220, fill=255)
    paint.putalpha(mask)
    image.alpha_composite(paint)
    return image


def master_icon() -> Image.Image:
    image = background()
    # Soft shadow keeps the shield readable on light and dark docks.
    shadow = Image.new("RGBA", image.size, (0, 0, 0, 0))
    points = [(512, 170), (770, 260), (735, 610), (512, 855), (289, 610), (254, 260)]
    ImageDraw.Draw(shadow).polygon(points, fill=(0, 20, 30, 120))
    image.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(20)), (0, 18))
    draw = ImageDraw.Draw(image)
    draw.polygon(points, fill=(210, 248, 238, 255))
    draw.line(points + [points[0]], fill=(255, 255, 255, 255), width=18, joint="curve")
    # Antenna and friendly mascot face.
    draw.line((512, 170, 512, 105), fill=(210, 248, 238, 255), width=18)
    draw.ellipse((482, 75, 542, 135), fill=(94, 234, 212, 255))
    for cx in (410, 614):
        draw.ellipse((cx - 62, 365, cx + 62, 489), fill=(15, 45, 68, 255))
        draw.ellipse((cx - 22, 397, cx + 22, 441), fill=(255, 255, 255, 255))
    draw.arc((405, 475, 619, 625), start=15, end=165, fill=(15, 45, 68, 255), width=18)
    # Database badge: the scanner's data source.
    draw.rounded_rectangle((300, 585, 535, 770), radius=28, fill=(15, 118, 110, 255))
    draw.ellipse((300, 545, 535, 645), fill=(94, 234, 212, 255), outline=(255, 255, 255, 255), width=8)
    draw.rectangle((300, 595, 535, 735), fill=(15, 118, 110, 255))
    draw.arc((300, 685, 535, 785), start=0, end=180, fill=(210, 248, 238, 255), width=8)
    draw.line((300, 650, 535, 650), fill=(210, 248, 238, 255), width=8)
    # Magnifying glass: the scan action, kept large for small icon sizes.
    draw.ellipse((585, 500, 825, 740), fill=(15, 45, 68, 230), outline=(255, 255, 255, 255), width=18)
    draw.ellipse((620, 535, 790, 705), fill=(210, 248, 238, 255))
    draw.line((770, 690, 875, 805), fill=(255, 255, 255, 255), width=30)
    return image


def write_icons(master: Image.Image) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    # Preserve every existing PNG's dimensions and filename, including Windows
    # tiles and the iOS asset set.
    for path in OUT.glob("*.png"):
        with Image.open(path) as old:
            size = old.size
        master.resize(size, Image.Resampling.LANCZOS).save(path)
    master.save(OUT / "icon.ico", format="ICO", sizes=[(16, 16), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    iconutil = shutil.which("iconutil")
    if iconutil:
        with tempfile.TemporaryDirectory() as tmp:
            iconset = Path(tmp) / "icon.iconset"
            iconset.mkdir()
            entries = [(16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2), (1024, 1)]
            for base, scale in entries:
                dimension = base * scale
                suffix = "@2x" if scale == 2 else ""
                master.resize((dimension, dimension), Image.Resampling.LANCZOS).save(iconset / f"icon_{base}x{base}{suffix}.png")
            subprocess.run([iconutil, "-c", "icns", "-o", str(OUT / "icon.icns"), str(iconset)], check=True)
    else:
        master.save(OUT / "icon.icns", format="ICNS")


if __name__ == "__main__":
    write_icons(master_icon())
    print(f"Generated piiscan mascot icons in {OUT}")
