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


def super_block():
    # A 3x3 grid of glowing XP nuggets on a dark XP-green field.
    px = blank(XP_DARK)
    for gy in range(3):
        for gx in range(3):
            x0, y0 = 1 + gx * 5, 1 + gy * 5
            for y in range(y0, y0 + 4):
                for x in range(x0, x0 + 4):
                    px[y][x] = XP_GREEN
            px[y0 + 1][x0 + 1] = XP_BRIGHT
            px[y0 + 2][x0 + 2] = XP_BRIGHT
    return px


def super_nugget():
    # One glowing nugget blob on transparency.
    px = [[(0, 0, 0, 0)] * 16 for _ in range(16)]
    for y in range(5, 12):
        for x in range(4, 13):
            inset = 2 if y in (5, 11) else 0
            if inset:
                if x < 4 + inset or x > 12 - inset:
                    continue
            px[y][x] = XP_GREEN
    for y in range(7, 10):
        for x in range(6, 11):
            px[y][x] = XP_BRIGHT
    return px


def lantern_side():
    # Iron frame with a glowing XP bulb band.
    px = side()
    for y in range(6, 10):
        for x in range(3, 13):
            px[y][x] = XP_BRIGHT if y in (7, 8) else XP_GREEN
    for y in range(16):
        for x in (2, 13):
            px[y][x] = IRON_DARK
    return px


def bag_side():
    # Dark woven body with a glowing capture pocket.
    px = blank((52, 48, 64, 255))
    for y in range(16):
        for x in range(16):
            if x in (0, 15) or y in (0, 15):
                px[y][x] = (30, 27, 40, 255)
            elif (x + y) % 4 == 0:
                px[y][x] = (66, 60, 82, 255)
    for y in range(5, 11):
        for x in range(4, 12):
            px[y][x] = XP_GREEN if y in (5, 10) or x in (4, 11) else XP_DARK
    px[7][7] = px[7][8] = px[8][7] = px[8][8] = XP_BRIGHT
    return px


def cake_side():
    # White iced cake with a glowing XP-green drizzle band.
    px = blank((226, 214, 190, 255))
    for y in range(16):
        for x in range(16):
            if y in (0, 15) or x in (0, 15):
                px[y][x] = (196, 178, 150, 255)
    for y in range(3, 6):
        for x in range(2, 14):
            px[y][x] = XP_GREEN
    px[3][3] = px[3][8] = px[3][12] = XP_BRIGHT
    return px


def cake_slice():
    px = [[(0, 0, 0, 0)] * 16 for _ in range(16)]
    for y in range(4, 12):
        for x in range(3, 13):
            px[y][x] = (226, 214, 190, 255)
    for x in range(3, 13):
        px[4][x] = XP_GREEN
        px[5][x] = XP_BRIGHT
    for y in range(6, 12):
        px[y][12] = (196, 178, 150, 255)
    return px


def cake_base():
    px = [[(0, 0, 0, 0)] * 16 for _ in range(16)]
    for y in range(6, 11):
        for x in range(3, 13):
            px[y][x] = (196, 160, 110, 255)
    for x in range(5, 11):
        px[5][x] = (160, 128, 84, 255)
    return px


def generated():
    return {
        ASSETS / "textures" / "block" / "experience_hatch_side.png": png_rgba(16, 16, side()),
        ASSETS / "textures" / "block" / "experience_hatch_front.png": png_rgba(16, 16, front()),
        ASSETS / "textures" / "block" / "super_experience_block.png": png_rgba(16, 16, super_block()),
        ASSETS / "textures" / "item" / "super_experience_nugget.png": png_rgba(16, 16, super_nugget()),
        ASSETS / "textures" / "block" / "experience_lantern_side.png": png_rgba(16, 16, lantern_side()),
        ASSETS / "textures" / "block" / "ender_woven_bag_side.png": png_rgba(16, 16, bag_side()),
        ASSETS / "textures" / "block" / "experience_cake_side.png": png_rgba(16, 16, cake_side()),
        ASSETS / "textures" / "item" / "experience_cake_slice.png": png_rgba(16, 16, cake_slice()),
        ASSETS / "textures" / "item" / "experience_cake_base.png": png_rgba(16, 16, cake_base()),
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
