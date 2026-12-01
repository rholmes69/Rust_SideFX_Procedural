"""Generates the ProcForge icons (PNG sizes + a multi-size .ico) with no
third-party dependencies. Run from the project root:  python tools/make_icons.py
The badge: three nodes on a dark tile, wired into a third, with a blue display flag."""

import math
import os
import struct
import zlib

S = 256


def png_bytes(w, h, rgba):
    raw = b"".join(b"\x00" + bytes(rgba[y * w * 4:(y + 1) * w * 4]) for y in range(h))

    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def sd_round_rect(px, py, x0, y0, x1, y1, r):
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    hx, hy = (x1 - x0) / 2 - r, (y1 - y0) / 2 - r
    qx, qy = abs(px - cx) - hx, abs(py - cy) - hy
    return math.hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - r


def sd_segment(px, py, ax, ay, bx, by, r):
    pax, pay, bax, bay = px - ax, py - ay, bx - ax, by - ay
    h = max(0.0, min(1.0, (pax * bax + pay * bay) / (bax * bax + bay * bay)))
    return math.hypot(pax - bax * h, pay - bay * h) - r


def bezier_pts(a, b, n=24):
    (ax, ay), (bx, by) = a, b
    dy = (by - ay) * 0.5
    c1, c2 = (ax, ay + dy), (bx, by - dy)
    out = []
    for i in range(n + 1):
        t = i / n
        u = 1 - t
        x = u ** 3 * ax + 3 * u * u * t * c1[0] + 3 * u * t * t * c2[0] + t ** 3 * bx
        y = u ** 3 * ay + 3 * u * u * t * c1[1] + 3 * u * t * t * c2[1] + t ** 3 * by
        out.append((x, y))
    return out


NODES = [  # (x0, y0, x1, y1, colour)
    (30, 52, 116, 92, (78, 128, 196)),
    (140, 52, 226, 92, (92, 160, 96)),
    (85, 166, 171, 206, (236, 138, 44)),
]
WIRES = [bezier_pts((73, 92), (110, 166)), bezier_pts((183, 92), (146, 166))]


def layers(px, py):
    """Yield (signed distance, rgb) for each shape back to front."""
    t = py / S
    bg = (int(52 - 18 * t), int(56 - 18 * t), int(64 - 18 * t))
    yield sd_round_rect(px, py, 6, 6, 250, 250, 46), bg
    for pts in WIRES:
        d = min(sd_segment(px, py, *pts[i], *pts[i + 1], 5.5) for i in range(len(pts) - 1))
        yield d, (225, 225, 230)
    for (x0, y0, x1, y1, col) in NODES:
        yield sd_round_rect(px, py, x0 - 3, y0 - 3, x1 + 3, y1 + 3, 10), (18, 20, 24)
        yield sd_round_rect(px, py, x0, y0, x1, y1, 8), col
    # display flag on the output node, ports
    yield sd_round_rect(px, py, 151, 166, 171, 206, 6), (80, 160, 255)
    for (cx, cy) in [(73, 92), (183, 92), (110, 166), (146, 166), (128, 206)]:
        yield math.hypot(px - cx, py - cy) - 8, (240, 240, 245)


def render():
    img = bytearray(S * S * 4)
    for y in range(S):
        for x in range(S):
            px, py = x + 0.5, y + 0.5
            r = g = b = a = 0.0
            for d, (cr, cg, cb) in layers(px, py):
                cov = max(0.0, min(1.0, 0.5 - d))
                if cov <= 0:
                    continue
                # "over" compositing, premultiplied
                r = cr / 255 * cov + r * (1 - cov)
                g = cg / 255 * cov + g * (1 - cov)
                b = cb / 255 * cov + b * (1 - cov)
                a = cov + a * (1 - cov)
            i = (y * S + x) * 4
            if a > 0:
                img[i:i + 4] = bytes([round(r / a * 255), round(g / a * 255), round(b / a * 255), round(a * 255)])
    return img


def downscale(img, n):
    f = S // n
    out = bytearray(n * n * 4)
    for y in range(n):
        for x in range(n):
            acc = [0, 0, 0, 0]
            for yy in range(y * f, y * f + f):
                for xx in range(x * f, x * f + f):
                    i = (yy * S + xx) * 4
                    al = img[i + 3]
                    for c in range(3):
                        acc[c] += img[i + c] * al
                    acc[3] += al
            o = (y * n + x) * 4
            if acc[3]:
                out[o:o + 4] = bytes([acc[0] // acc[3], acc[1] // acc[3], acc[2] // acc[3], acc[3] // (f * f)])
    return out


def main():
    out_dir = os.path.join("assets", "icons")
    os.makedirs(out_dir, exist_ok=True)
    big = render()
    pngs = {}
    for n in [256, 64, 48, 32, 16]:
        data = png_bytes(n, n, big if n == S else downscale(big, n))
        pngs[n] = data
        with open(os.path.join(out_dir, f"procforge-{n}.png"), "wb") as f:
            f.write(data)
    sizes = [16, 32, 48, 64, 256]
    header = struct.pack("<HHH", 0, 1, len(sizes))
    offset = 6 + 16 * len(sizes)
    entries, blobs = b"", b""
    for n in sizes:
        d = pngs[n]
        entries += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(d), offset)
        offset += len(d)
        blobs += d
    with open(os.path.join(out_dir, "procforge.ico"), "wb") as f:
        f.write(header + entries + blobs)
    print("icons written to", out_dir)


if __name__ == "__main__":
    main()
