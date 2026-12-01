#!/usr/bin/env python3
"""Generate quick's source icons with Pillow.

Outputs:
  src-tauri/icons/source-1024.png   app icon source (run `npx tauri icon` on it)
  src-tauri/icons/tray-template.png macOS menu-bar template (black on transparent)

Usage: npm run icons
"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

OUT = Path(__file__).resolve().parent.parent / "src-tauri" / "icons"
OUT.mkdir(parents=True, exist_ok=True)


def draw_glyph(draw: ImageDraw.ImageDraw, size: int, fill, cx: float, cy: float, r: float, w: float):
    """A stylised 'q': a ring plus a lightning-fast tail."""
    draw.ellipse([cx - r, cy - r, cx + r, cy + r], outline=fill, width=int(w))
    # tail: a slanted bar from the lower-right of the ring downwards
    tail = [
        (cx + r * 0.45, cy + r * 0.35),
        (cx + r * 0.45 + w, cy + r * 0.35 - w * 0.2),
        (cx + r * 1.15 + w * 0.3, cy + r * 1.25),
        (cx + r * 1.15 - w * 0.7, cy + r * 1.25 + w * 0.2),
    ]
    draw.polygon(tail, fill=fill)


def app_icon():
    s = 1024
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    # vertical indigo → violet gradient
    grad = Image.new("RGBA", (s, s))
    gd = ImageDraw.Draw(grad)
    top, bottom = (99, 102, 241), (168, 85, 247)
    for y in range(s):
        t = y / (s - 1)
        gd.line([(0, y), (s, y)], fill=tuple(int(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,))
    mask = Image.new("L", (s, s), 0)
    ImageDraw.Draw(mask).rounded_rectangle([64, 64, s - 64, s - 64], radius=200, fill=255)
    img.paste(grad, (0, 0), mask)

    glyph = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    draw_glyph(ImageDraw.Draw(glyph), s, (255, 255, 255, 255), s * 0.47, s * 0.45, s * 0.2, s * 0.075)
    shadow = glyph.copy().filter(ImageFilter.GaussianBlur(12))
    shadow_alpha = shadow.split()[3].point(lambda a: a * 0.35)
    shadow = Image.new("RGBA", (s, s), (40, 20, 90, 0))
    shadow.putalpha(shadow_alpha)
    img.alpha_composite(shadow, (0, 10))
    img.alpha_composite(glyph)
    img.save(OUT / "source-1024.png")


def tray_icon():
    # Draw large then downsample for smooth edges; 44px = 22pt @2x.
    big = 352
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    draw_glyph(ImageDraw.Draw(img), big, (0, 0, 0, 255), big * 0.44, big * 0.42, big * 0.26, big * 0.11)
    img.resize((44, 44), Image.LANCZOS).save(OUT / "tray-template.png")


if __name__ == "__main__":
    app_icon()
    tray_icon()
    print(f"icons written to {OUT}")
