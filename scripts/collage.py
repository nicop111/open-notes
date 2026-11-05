#!/usr/bin/env python3
"""App-store style collages of the screenshots for the README.

    scripts/collage.py android <dir with android-*.png> <output .png>
    scripts/collage.py desktop <dir with desktop-*.png> <output .png>

Each screenshot stands on a panel in the colors of the theme it shows (from
design/palette.json), with a caption above it: phones in a thin bezel, cut off at the bottom;
desktop windows whole, with a shadow. Needs Pillow.
"""

import json
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parent.parent
FONTS = Path("/usr/share/fonts/truetype/noto")

# Per collage: (screenshot, theme, light/dark, headline, subline). The screenshots must show
# the same theme (scripts/android-screenshots.sh, desktop/opennotes-gtk/examples/readme_shots.rs).
PANELS = {
    "android": [
        ("android-folders", "amber", "light", "Organized", "Folders, smart folders and tags"),
        ("android-note", "forest", "light", "Rich notes", "Checklists, tables and lists"),
        ("android-formulas", "ocean", "dark", "Formulas", "LaTeX right in the text"),
        ("android-list", "lavender", "light", "Encrypted", "On the device and in sync"),
        ("android-clipboard", "rose", "light", "Clipboard", "Snippets that expire, synced"),
    ],
    "desktop": [
        ("desktop-light", "amber", "light", "Made for GNOME", "GTK 4 and libadwaita, encrypted on disk"),
        ("desktop-dark", "lavender", "dark", "Light or dark", "Five color themes, formulas included"),
    ],
}

# Panel size, shown width of the screenshot, its top, and the caption font sizes.
LAYOUT = {
    "android": dict(panel=(640, 1300), width=500, top=240, fonts=(58, 30), caption=(78, 162)),
    "desktop": dict(panel=(1500, 1180), width=1320, top=270, fonts=(72, 36), caption=(88, 186)),
}
BEZEL = 14
RADIUS = 56


def hex_color(value: str) -> tuple[int, int, int]:
    value = value.lstrip("#")
    return tuple(int(value[i : i + 2], 16) for i in (0, 2, 4))


def rounded_mask(size: tuple[int, int], radius: int) -> Image.Image:
    mask = Image.new("L", size, 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, size[0] - 1, size[1] - 1), radius, fill=255)
    return mask


def scaled(shot: Image.Image, width: int) -> Image.Image:
    return shot.resize((width, round(shot.height * width / shot.width)), Image.LANCZOS)


def phone(shot: Image.Image, width: int) -> Image.Image:
    """The screenshot with rounded corners in a thin dark bezel."""
    screen = scaled(shot.convert("RGB"), width)
    size = (screen.width + 2 * BEZEL, screen.height + 2 * BEZEL)
    body = Image.new("RGBA", size, (0, 0, 0, 0))
    body.paste((24, 24, 24, 255), (0, 0), rounded_mask(size, RADIUS + BEZEL))
    body.paste(screen, (BEZEL, BEZEL), rounded_mask(screen.size, RADIUS))
    return body


def panel(kind: str, shot: Path, colors: dict, dark: bool, headline: str, subline: str) -> Image.Image:
    layout = LAYOUT[kind]
    width, height = layout["panel"]
    bg = hex_color(colors["surfaceContainerHigh" if dark else "primaryContainer"])
    ink = hex_color(colors["primary" if dark else "onPrimaryContainer"])
    sub = hex_color(colors["onSurfaceVariant"])
    img = Image.new("RGBA", (width, height), bg + (255,))
    draw = ImageDraw.Draw(img)
    big = ImageFont.truetype(str(FONTS / "NotoSans-Bold.ttf"), layout["fonts"][0])
    small = ImageFont.truetype(str(FONTS / "NotoSans-Medium.ttf"), layout["fonts"][1])
    draw.text((width / 2, layout["caption"][0]), headline, font=big, fill=ink, anchor="mt")
    draw.text((width / 2, layout["caption"][1]), subline, font=small, fill=sub, anchor="mt")

    image = Image.open(shot)
    # Desktop windows bring their own rounded corners (transparent pixels).
    body = phone(image, layout["width"]) if kind == "android" else scaled(image.convert("RGBA"), layout["width"])
    x, y = (width - body.width) // 2, layout["top"]
    shadow = Image.new("RGBA", img.size, (0, 0, 0, 0))
    shadow.paste((0, 0, 0, 90), (x, y + 18), body.split()[3])
    img.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(22)))
    img.alpha_composite(body, (x, y))
    return img


def main() -> None:
    kind, shots, out = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
    palette = {t["id"]: t for t in json.loads((ROOT / "design/palette.json").read_text())["themes"]}
    panels = PANELS[kind]
    width, height = LAYOUT[kind]["panel"]
    collage = Image.new("RGB", (width * len(panels), height))
    for i, (name, theme, mode, headline, subline) in enumerate(panels):
        image = panel(kind, shots / f"{name}.png", palette[theme][mode], mode == "dark", headline, subline)
        collage.paste(image, (i * width, 0))
    collage.save(out, optimize=True)
    print(out)


if __name__ == "__main__":
    main()
