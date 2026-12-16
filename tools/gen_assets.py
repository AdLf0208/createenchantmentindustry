#!/usr/bin/env python3
"""Regenerate every Create Enchantment Industry asset from code constants.

Run:  python3 tools/gen_assets.py          # write textures + icon.png
      python3 tools/gen_assets.py --check  # exit 1 if files differ from generated

Every texture pixel here is authored in this file; the generator never opens
the upstream jar. The slice evidence records the sha256 comparison against
the jar's texture entries (0 identical).
"""
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets" / "createenchantmentindustry"


def png_rgba(width, height, pixels):
    """pixels: rows of (r, g, b, a). Minimal PNG encoder."""

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    raw = b"".join(b"\x00" + b"".join(struct.pack("4B", *px) for px in row) for row in pixels)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


IRON = (138, 141, 145, 255)
IRON_DARK = (96, 99, 104, 255)
IRON_LIGHT = (176, 179, 184, 255)
XP_GREEN = (124, 189, 107, 255)
XP_BRIGHT = (168, 230, 139, 255)
XP_DARK = (65, 116, 57, 255)


def blank(color):
    return [[color] * 16 for _ in range(16)]


def side():
    px = blank(IRON)
    for y in range(16):
        for x in range(16):
            if x in (0, 15) or y in (0, 15):
                px[y][x] = IRON_DARK
            elif y in (4, 11) and 3 <= x <= 12:
                px[y][x] = IRON_LIGHT
    return px


def front():
    px = side()
    # The experience window: a green slot in the middle of the face.
    for y in range(5, 11):
        for x in range(4, 12):
            px[y][x] = XP_GREEN
            if y in (5, 10) or x in (4, 11):
                px[y][x] = XP_DARK
    for y in range(7, 9):
        for x in range(6, 10):
            px[y][x] = XP_BRIGHT
    return px


def icon():
    # 64x64: front face scaled 4x.
    face = front()
    return [[face[y // 4][x // 4] for x in range(64)] for y in range(64)]


def generated():
    return {
        ASSETS / "textures" / "block" / "experience_hatch_side.png": png_rgba(16, 16, side()),
        ASSETS / "textures" / "block" / "experience_hatch_front.png": png_rgba(16, 16, front()),
        ROOT / "icon.png": png_rgba(64, 64, icon()),
    }


def main():
    check = "--check" in sys.argv[1:]
    out = generated()
    rc = 0
    for path, data in sorted(out.items()):
        if check:
            if not path.exists() or path.read_bytes() != data:
                print(f"DIFFERS: {path}")
                rc = 1
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            print(f"wrote {path} ({len(data)} B)")
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
