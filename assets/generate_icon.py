#!/usr/bin/env python3
"""Generates Mullion's application icon.

The mark is a casement window seen head-on: a rounded frame split by a
full-height vertical mullion - the bar the app is named after - crossed by a
transom set high, the way a real casement is divided. Read at 16px it is a
divided window; read large it keeps a warm metallic gradient.

The frame is drawn as an *outline* rather than a filled square with a gap
cut out of it. A filled square split down the middle renders as two vertical
bars, which at tray size is the universal pause glyph - the connecting frame
is what keeps it reading as a window.

Committed as a generator rather than a binary blob so the icon can be
adjusted (colour, weight, proportions) without a design tool, and so the
.ico can be rebuilt from source:

    python3 assets/generate_icon.py

Writes assets/mullion.ico (embedded in the exe, so Explorer, the taskbar
and the installer all use it), assets/mullion-32.rgba (raw pixels the tray
icon includes directly, since nothing in the build can decode a PNG), and
two previews for eyeballing the result. No third-party dependencies on
purpose - this has to run on a bare WSL box.
"""

import math
import struct
import zlib
from pathlib import Path

OUT_DIR = Path(__file__).resolve().parent

# Windows asks for these at various DPIs; 256 is what File Explorer's
# extra-large view and the installer use.
ICON_SIZES = [16, 20, 24, 32, 48, 64, 128, 256]

# Supersampling factor. 4x is plenty for shapes this geometric and keeps
# the 256px pass fast in pure Python.
SS = 4

# Geometry, in fractions of the icon's side.
MARGIN = 0.085  # space around the frame, so it doesn't crowd neighbours
STROKE = 0.115  # frame, mullion and transom all share one weight
RADIUS = 0.195  # outer corner rounding
TRANSOM_Y = 0.415  # centre of the horizontal bar, measured from the top

# Warm terracotta, matching the accent already used in the app's UI. Light
# enough at the top to hold up against a dark taskbar, saturated enough at
# the bottom to stay visible on a light one.
TOP_COLOR = (0xF2, 0xB0, 0x7E)
BOTTOM_COLOR = (0xC2, 0x5E, 0x33)


def lerp(a, b, t):
    return a + (b - a) * t


def inside_rounded_rect(x, y, x0, y0, x1, y1, r):
    """True if (x, y) falls inside a rounded rectangle."""
    if x1 - x0 <= 0 or y1 - y0 <= 0:
        return False
    r = min(r, (x1 - x0) / 2, (y1 - y0) / 2)
    # Clamp into the straight-edged core; whatever is left over is the
    # corner arc, so a plain distance test finishes the job.
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    return math.hypot(x - cx, y - cy) <= r


def covers(x, y):
    """The mark itself, evaluated in a 0..1 unit square."""
    x0, y0 = MARGIN, MARGIN
    x1, y1 = 1.0 - MARGIN, 1.0 - MARGIN

    if not inside_rounded_rect(x, y, x0, y0, x1, y1, RADIUS):
        return False

    # Inside the outer frame. The frame band itself is everything that is
    # *not* inside the inset rectangle.
    inner_r = max(RADIUS - STROKE, 0.02)
    in_opening = inside_rounded_rect(
        x, y, x0 + STROKE, y0 + STROKE, x1 - STROKE, y1 - STROKE, inner_r
    )
    if not in_opening:
        return True

    # Within the opening, only the two glazing bars are painted.
    half = STROKE / 2
    on_mullion = abs(x - 0.5) <= half
    on_transom = abs(y - TRANSOM_Y) <= half
    return on_mullion or on_transom


def render(size):
    """Renders one RGBA image, supersampled then box-filtered down."""
    hi = size * SS
    # Premultiplied accumulation, so downsampling an edge between an opaque
    # pixel and a transparent one doesn't drag the fill colour toward black.
    rows = []
    for py in range(size):
        row = bytearray()
        for px in range(size):
            r_acc = g_acc = b_acc = a_acc = 0
            for sy in range(SS):
                yy = (py * SS + sy + 0.5) / hi
                for sx in range(SS):
                    xx = (px * SS + sx + 0.5) / hi
                    if not covers(xx, yy):
                        continue
                    t = yy
                    r_acc += lerp(TOP_COLOR[0], BOTTOM_COLOR[0], t)
                    g_acc += lerp(TOP_COLOR[1], BOTTOM_COLOR[1], t)
                    b_acc += lerp(TOP_COLOR[2], BOTTOM_COLOR[2], t)
                    a_acc += 255
            samples = SS * SS
            alpha = a_acc / samples
            if alpha <= 0:
                row += bytes(4)
                continue
            # Un-premultiply: the colour accumulators only summed covered
            # samples, so divide by the covered count, not the total.
            covered = a_acc / 255
            row += bytes(
                (
                    int(round(r_acc / covered)),
                    int(round(g_acc / covered)),
                    int(round(b_acc / covered)),
                    int(round(alpha)),
                )
            )
        rows.append(bytes(row))
    return rows


def png_bytes(rows, size):
    def chunk(tag, payload):
        body = tag + payload
        return struct.pack(">I", len(payload)) + body + struct.pack(">I", zlib.crc32(body))

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    # Filter type 0 (none) on every scanline: these images are tiny and
    # mostly flat, so the extra filtering buys nothing.
    raw = b"".join(b"\x00" + row for row in rows)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def ico_bytes(images):
    """Packs PNG-encoded entries into a single .ico."""
    count = len(images)
    header = struct.pack("<HHH", 0, 1, count)
    # Directory entries are fixed-width, so payloads start after all of them.
    offset = len(header) + count * 16
    entries = b""
    payloads = b""
    for size, data in images:
        entries += struct.pack(
            "<BBBBHHII",
            size if size < 256 else 0,  # 0 means 256 in this format
            size if size < 256 else 0,
            0,
            0,
            1,
            32,
            len(data),
            offset,
        )
        payloads += data
        offset += len(data)
    return header + entries + payloads


def main():
    images = []
    for size in ICON_SIZES:
        data = png_bytes(render(size), size)
        images.append((size, data))
        print(f"  rendered {size}x{size} ({len(data)} bytes)")

    ico_path = OUT_DIR / "mullion.ico"
    ico_path.write_bytes(ico_bytes(images))
    print(f"wrote {ico_path} ({ico_path.stat().st_size} bytes)")

    # Raw RGBA for the tray icon: `tray_icon::Icon::from_rgba` wants
    # pixels, and pulling in a PNG decoder just to unpack our own artwork
    # at startup would be silly.
    rgba_path = OUT_DIR / "mullion-32.rgba"
    rgba_path.write_bytes(b"".join(render(32)))
    print(f"wrote {rgba_path} ({rgba_path.stat().st_size} bytes)")

    preview = OUT_DIR / "mullion-preview.png"
    preview.write_bytes(png_bytes(render(256), 256))
    print(f"wrote {preview}")

    # Nearest-neighbour blow-up of the 16px pass, so the tray-size result
    # can be judged as actual pixels rather than guessed at.
    scale = 16
    small = render(16)
    big = []
    for row in small:
        wide = b"".join(row[i * 4 : i * 4 + 4] * scale for i in range(16))
        big.extend([wide] * scale)
    tray = OUT_DIR / "mullion-tray-check.png"
    tray.write_bytes(png_bytes(big, 16 * scale))
    print(f"wrote {tray}")


if __name__ == "__main__":
    main()
