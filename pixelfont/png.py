"""Minimal PNG writer and bitmap preview helpers (no dependencies)."""
import struct, zlib

def write_png(path, pixels, scale=1):
    """pixels: list of rows of (r,g,b) tuples."""
    h = len(pixels) * scale
    w = len(pixels[0]) * scale
    raw = bytearray()
    for row in pixels:
        line = bytearray([0])
        for (r, g, b) in row:
            line += bytes((r, g, b)) * scale
        for _ in range(scale):
            raw += line
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
    data += chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")
    open(path, "wb").write(data)

def sheet(blocks, cols, cell_w, rows_h, gap=2, fg=(230, 233, 240), bg=(22, 25, 31), grid=(34, 38, 46), guides=None):
    """Lay out bitmap blocks ([str rows]) on a sheet with a faint cell grid."""
    n = len(blocks)
    lines = (n + cols - 1) // cols
    W = cols * (cell_w + gap) + gap
    H = lines * (rows_h + gap) + gap
    px = [[bg] * W for _ in range(H)]
    for i, rows in enumerate(blocks):
        ox = gap + (i % cols) * (cell_w + gap)
        oy = gap + (i // cols) * (rows_h + gap)
        for y in range(rows_h):
            for x in range(cell_w):
                c = grid if ((x // 12) + y // 1) % 2 == 0 and (guides and y in guides) else (bg if (x // 12) % 2 == 0 else (26, 29, 36))
                ch = rows[y][x] if y < len(rows) and x < len(rows[y]) else "."
                px[oy + y][ox + x] = fg if ch == "#" else c
    return px
