"""Write the app icon source (1024x1024 RGBA PNG): a black tile with the
orange Rapture mark, taken from the vendor software's own icon
(skins/theme1/DeviceDriver.ico in the vendor software, not part of this repository).

Usage: python -I tools/make_icon.py <DeviceDriver.ico> <out.png>
       the sizes in assets/ (icon-*.png, rapture.ico) were made from <out.png>
Pure standard library.
"""

import struct
import sys
import zlib

N = 1024
ORANGE = (0xFF, 0x80, 0x00)  # clear orange; the vendor mark (#FF4F00) reads as red


def cover(x, y, x0, y0, x1, y1, r):
    """Coverage (0..1) of pixel centre (x, y) by a rounded rectangle."""
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    d = ((x - cx) ** 2 + (y - cy) ** 2) ** 0.5
    return max(0.0, min(1.0, r - d + 0.5))


class Canvas:
    def __init__(self):
        self.px = [[0.0, 0.0, 0.0, 0.0] for _ in range(N * N)]

    def fill(self, x0, y0, x1, y1, r, rgb, alpha=1.0, soft=0.0):
        """Rounded rect; `soft` > 0 fades the edge over that many pixels."""
        pad = soft + 1
        for y in range(max(0, int(y0 - pad)), min(N, int(y1 + pad) + 1)):
            for x in range(max(0, int(x0 - pad)), min(N, int(x1 + pad) + 1)):
                px, py = x + 0.5, y + 0.5
                if soft:
                    cx = min(max(px, x0 + r), x1 - r)
                    cy = min(max(py, y0 + r), y1 - r)
                    d = ((px - cx) ** 2 + (py - cy) ** 2) ** 0.5 - r
                    a = 1.0 if d <= 0 else max(0.0, 1 - d / soft) ** 2
                else:
                    a = cover(px, py, x0, y0, x1, y1, r)
                a *= alpha
                if a <= 0:
                    continue
                p = self.px[y * N + x]
                for i in range(3):
                    p[i] = p[i] * (1 - a) + rgb[i] * a
                p[3] = p[3] + (1 - p[3]) * a

    def png(self):
        rows = []
        for y in range(N):
            row = bytearray([0])
            for x in range(N):
                r, g, b, a = self.px[y * N + x]
                row += bytes((int(r), int(g), int(b), int(a * 255)))
            rows.append(bytes(row))

        def chunk(tag, data):
            c = tag + data
            return struct.pack(">I", len(data)) + c + struct.pack(">I", zlib.crc32(c))

        out = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0))
        return out + chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b"")


def logo_alpha(ico_path):
    """Alpha mask (64x64, 0..1, top-down) of the 64 px 32-bit entry of the
    vendor icon (DeviceDriver.ico: the orange Rapture "R" mark)."""
    d = open(ico_path, "rb").read()
    count = struct.unpack("<H", d[4:6])[0]
    for i in range(count):
        w, h, _, _, _, bpp, size, off = struct.unpack("<BBBBHHII", d[6 + 16 * i : 22 + 16 * i])
        if w == 64 and h == 64 and bpp == 32:
            b = d[off : off + size]
            hs = struct.unpack("<I", b[:4])[0]
            px = b[hs : hs + 64 * 64 * 4]
            return [[px[((63 - y) * 64 + x) * 4 + 3] / 255 for x in range(64)] for y in range(64)]
    raise SystemExit("no 64x64 32-bit image in " + ico_path)


def cubic(p0, p1, p2, p3, t):
    """Catmull-Rom."""
    return p1 + 0.5 * t * (p2 - p0 + t * (2 * p0 - 5 * p1 + 4 * p2 - p3 + t * (3 * (p1 - p2) + p3 - p0)))


def sample(a, x, y):
    """Bicubic sample of the 64x64 mask at continuous (x, y), pixel centres at +0.5."""
    x -= 0.5
    y -= 0.5
    ix, iy = int(x // 1), int(y // 1)
    fx, fy = x - ix, y - iy

    def at(xx, yy):
        if 0 <= xx < 64 and 0 <= yy < 64:
            return a[yy][xx]
        return 0.0

    rows = [cubic(*(at(ix + k, iy + j) for k in (-1, 0, 1, 2)), fx) for j in (-1, 0, 1, 2)]
    return cubic(*rows, fy)


def main():
    alpha = logo_alpha(sys.argv[1])
    c = Canvas()
    c.fill(16, 16, N - 16, N - 16, 224, (8, 8, 10))  # black tile
    # The mark, upscaled and re-thresholded so its edges are crisp at 1024 px.
    box, x0, y0 = 660, (N - 660) / 2, (N - 660) / 2
    k = 64 / box
    edge = 0.09  # half-width of the anti-aliased edge, in mask units
    for y in range(int(y0), int(y0 + box)):
        for x in range(int(x0), int(x0 + box)):
            v = sample(alpha, (x + 0.5 - x0) * k, (y + 0.5 - y0) * k)
            a = min(1.0, max(0.0, (v - 0.5) / (2 * edge) + 0.5))
            if a > 0:
                p = c.px[y * N + x]
                for i in range(3):
                    p[i] = p[i] * (1 - a) + ORANGE[i] * a
    open(sys.argv[2], "wb").write(c.png())


if __name__ == "__main__":
    main()
