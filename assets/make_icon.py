"""Draw assets/kabs.ico (a box pressed between two bars) with no dependencies."""
import struct
import zlib
from pathlib import Path

ORANGE, TEAL, CLEAR = (242, 169, 59, 255), (37, 99, 108, 255), (0, 0, 0, 0)


def pixel(x, y):
    """Colour at a point of a 64 x 64 canvas."""
    def inside(x0, y0, x1, y1):
        return x0 <= x < x1 and y0 <= y < y1

    if inside(8, 6, 56, 14) or inside(8, 50, 56, 58) or inside(29, 20, 35, 44):
        return ORANGE
    return TEAL if inside(14, 18, 50, 46) else CLEAR


def png(size):
    rows = b"".join(
        b"\0" + bytes(c for x in range(size) for c in pixel(x * 64 / size, y * 64 / size))
        for y in range(size)
    )

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")


def main():
    sizes = [16, 24, 32, 48, 64, 128, 256]
    images = [png(s) for s in sizes]
    offset = 6 + 16 * len(sizes)
    entries = b""
    for size, data in zip(sizes, images):
        entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    target = Path(__file__).with_name("kabs.ico")
    target.write_bytes(struct.pack("<HHH", 0, 1, len(sizes)) + entries + b"".join(images))


if __name__ == "__main__":
    main()
