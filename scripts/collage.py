#!/usr/bin/env python3
"""App-store style collage of the Android screenshots for the README.

    scripts/collage.py <dir with android-*.png> <output .png>

Each phone stands on a panel in the colors of the theme it shows (from design/palette.json),
with a caption above it. Needs Pillow.
"""

import json
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parent.parent
FONTS = Path("/usr/share/fonts/truetype/noto")

# (screenshot, theme, light/dark, headline, subline)
PANELS = [
    ("android-folders", "amber", "light", "Organized", "Folders, smart folders and tags"),
    ("android-note", "amber", "light", "Rich notes", "Checklists, tables and lists"),
    ("android-formulas", "amber", "dark", "Formulas", "LaTeX right in the text"),
    ("android-list", "amber", "light", "Encrypted", "On the device and in sync"),
    ("android-clipboard", "ocean", "light", "Clipboard", "Snippets that expire, synced"),
]

PANEL_W, PANEL_H = 640, 1300
PHONE_W = 500  # screen width in the collage
BEZEL = 14
RADIUS = 56


def hex_color(value: str) -> tuple[int, int, int]:
    value = value.lstrip("#")
    return tuple(int(value[i : i + 2], 16) for i in (0, 2, 4))


def rounded_mask(size: tuple[int, int], radius: int) -> Image.Image:
    mask = Image.new("L", size, 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, size[0] - 1, size[1] - 1), radius, fill=255)
    return mask


def phone(screen: Image.Image) -> Image.Image:
    """The screenshot with rounded corners in a thin dark bezel."""
    h = round(screen.height * PHONE_W / screen.width)
    screen = screen.convert("RGB").resize((PHONE_W, h), Image.LANCZOS)
    size = (PHONE_W + 2 * BEZEL, h + 2 * BEZEL)
    body = Image.new("RGBA", size, (0, 0, 0, 0))
    body.paste((24, 24, 24, 255), (0, 0), rounded_mask(size, RADIUS + BEZEL))
    body.paste(screen, (BEZEL, BEZEL), rounded_mask(screen.size, RADIUS))
    return body


def panel(shot: Path, colors: dict, headline: str, subline: str) -> Image.Image:
    dark = colors["_dark"]
    bg = hex_color(colors["surfaceContainerHigh" if dark else "primaryContainer"])
    ink = hex_color(colors["primary" if dark else "onPrimaryContainer"])
    sub = hex_color(colors["onSurfaceVariant"])
    img = Image.new("RGBA", (PANEL_W, PANEL_H), bg + (255,))
    draw = ImageDraw.Draw(img)
    big = ImageFont.truetype(str(FONTS / "NotoSans-Bold.ttf"), 58)
    small = ImageFont.truetype(str(FONTS / "NotoSans-Medium.ttf"), 30)
    draw.text((PANEL_W / 2, 78), headline, font=big, fill=ink, anchor="mt")
    draw.text((PANEL_W / 2, 162), subline, font=small, fill=sub, anchor="mt")

    body = phone(Image.open(shot))
    x, y = (PANEL_W - body.width) // 2, 240
    shadow = Image.new("RGBA", img.size, (0, 0, 0, 0))
    shadow.paste((0, 0, 0, 90), (x, y + 18), body.split()[3])
    img.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(22)))
    img.alpha_composite(body, (x, y))
    return img


def main() -> None:
    shots, out = Path(sys.argv[1]), Path(sys.argv[2])
    palette = {t["id"]: t for t in json.loads((ROOT / "design/palette.json").read_text())["themes"]}
    collage = Image.new("RGB", (PANEL_W * len(PANELS), PANEL_H))
    for i, (name, theme, mode, headline, subline) in enumerate(PANELS):
        colors = dict(palette[theme][mode], _dark=mode == "dark")
        collage.paste(panel(shots / f"{name}.png", colors, headline, subline), (i * PANEL_W, 0))
    collage.save(out, optimize=True)
    print(out)


if __name__ == "__main__":
    main()
