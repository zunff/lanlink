#!/usr/bin/env python3
"""Generate LanLink's application icon assets (Pillow required).

The mark is the in-app brand stamp: a pine rounded square with two paper-white
interlocking rings.  Small sizes are rendered from vector geometry (8x
supersampling) instead of being downscaled from one bitmap, so the rings stay
readable at 16/24/32 px in the title bar and taskbar.

Outputs (all generated, do not edit by hand):
  crates/app/assets/icon/lanlink-256.png   runtime window icon (embedded in the exe)
  crates/app/assets/icon/lanlink.ico       Windows exe resource (16..256 px)
  crates/app/assets/icon/lanlink.icns      macOS .app bundle icon (16..512 px)
  docs/icon.png                            256 px master for the README
  docs/icon-sizes.png                      preview sheet on dark / light bars

Usage:  python scripts/gen-icon.py
"""
from __future__ import annotations

import io
import os
import struct

from PIL import Image, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ICON_DIR = os.path.join(ROOT, "crates", "app", "assets", "icon")
DOCS_DIR = os.path.join(ROOT, "docs")

TILE = (47, 93, 78, 255)      # pine #2F5D4E, same as the in-app brand mark
INK = (247, 245, 239, 255)    # warm paper white
SS = 8                        # supersampling factor


def render(size: int) -> Image.Image:
    """Rounded-square tile + two bold interlocking rings at `size` px."""
    w = size * SS
    im = Image.new("RGBA", (w, w), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)

    # Geometry tuned so the mark still reads at 16 px: rings fill ~72% of the
    # tile width and the stroke is ~8.6% of the canvas (>=1.4 px at 16 px).
    margin = 0.020 * w
    radius = 0.235 * w
    ring_r = 0.190 * w
    stroke = 0.086 * w
    cx1, cx2, cy = 0.373 * w, 0.627 * w, 0.5 * w

    d.rounded_rectangle(
        [margin, margin, w - margin, w - margin], radius=radius, fill=TILE
    )
    for cx in (cx1, cx2):
        d.ellipse(
            [cx - ring_r, cy - ring_r, cx + ring_r, cy + ring_r],
            outline=INK,
            width=int(round(stroke)),
        )
    return im.resize((size, size), Image.Resampling.LANCZOS)


def png_bytes(im: Image.Image) -> bytes:
    buf = io.BytesIO()
    im.save(buf, format="PNG", optimize=True)
    return buf.getvalue()


def dib_bytes(im: Image.Image) -> bytes:
    """32-bit bottom-up BMP DIB + AND mask for classic .ico entries."""
    w, h = im.size
    px = im.load()
    xor = bytearray()
    for y in range(h - 1, -1, -1):
        for x in range(w):
            r, g, b, a = px[x, y]
            xor += bytes((b, g, r, a))
    and_stride = ((w + 31) // 32) * 4
    and_mask = bytearray()
    for y in range(h - 1, -1, -1):
        row = bytearray(and_stride)
        for x in range(w):
            if px[x, y][3] == 0:
                row[x // 8] |= 1 << (7 - (x % 8))
        and_mask += row
    header = struct.pack(
        "<IiiHHIIiiII",
        40, w, h * 2, 1, 32, 0, len(xor) + len(and_mask), 0, 0, 0, 0
    )
    return header + bytes(xor) + bytes(and_mask)


def write_ico(path: str, sizes: list[int]) -> None:
    blobs: list[tuple[int, bytes]] = []
    for s in sizes:
        im = render(s)
        # PNG compression for 256 px; classic DIB for the smaller entries.
        blobs.append((s, png_bytes(im) if s >= 256 else dib_bytes(im)))
    header = struct.pack("<HHH", 0, 1, len(blobs))
    offset = 6 + 16 * len(blobs)
    entries = b""
    body = b""
    for s, data in blobs:
        entries += struct.pack(
            "<BBBBHHII", s if s < 256 else 0, s if s < 256 else 0,
            0, 0, 1, 32, len(data), offset
        )
        body += data
        offset += len(data)
    with open(path, "wb") as f:
        f.write(header + entries + body)


def write_icns(path: str) -> None:
    # PNG-backed modern ICNS chunks (macOS 10.7+): 16/32/64/128/256/512 @1x/@2x.
    specs = [
        (b"icp4", 16), (b"icp5", 32), (b"icp6", 64),
        (b"ic07", 128), (b"ic08", 256), (b"ic09", 512),
        (b"ic11", 32), (b"ic12", 64), (b"ic13", 256), (b"ic14", 512),
    ]
    chunks = b""
    cache: dict[int, bytes] = {}
    for tag, size in specs:
        if size not in cache:
            cache[size] = png_bytes(render(size))
        data = cache[size]
        chunks += tag + struct.pack(">I", 8 + len(data)) + data
    with open(path, "wb") as f:
        f.write(b"icns" + struct.pack(">I", 8 + len(chunks)) + chunks)


def write_preview(path: str) -> None:
    """Preview sheet: native sizes on a dark taskbar-like strip and a light strip."""
    sizes = [16, 20, 24, 32, 48, 64, 128]
    pad = 20
    width = sum(sizes) + pad * (len(sizes) + 1)
    strip_h = 160
    dark = (32, 32, 32, 255)
    light = (243, 239, 230, 255)
    out = Image.new("RGBA", (width, strip_h * 2), dark)
    ImageDraw.Draw(out).rectangle([0, strip_h, width, strip_h * 2], fill=light)
    x = pad
    for s in sizes:
        ic = render(s)
        y = strip_h // 2 - s // 2
        out.alpha_composite(ic, (x, y))
        out.alpha_composite(ic, (x, strip_h + y))
        x += s + pad
    out.save(path)


def main() -> None:
    os.makedirs(ICON_DIR, exist_ok=True)
    os.makedirs(DOCS_DIR, exist_ok=True)
    master = render(256)
    master.save(os.path.join(ICON_DIR, "lanlink-256.png"), optimize=True)
    master.save(os.path.join(DOCS_DIR, "icon.png"), optimize=True)
    write_ico(
        os.path.join(ICON_DIR, "lanlink.ico"),
        [16, 20, 24, 32, 40, 48, 64, 128, 256],
    )
    write_icns(os.path.join(ICON_DIR, "lanlink.icns"))
    write_preview(os.path.join(DOCS_DIR, "icon-sizes.png"))
    print("wrote icons to", ICON_DIR)


if __name__ == "__main__":
    main()
