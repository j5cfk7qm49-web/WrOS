"""Exercise the installed helper and its actual PDFium store library."""

from contextlib import contextmanager
from pathlib import Path
import os
import socket
import struct
import subprocess
import sys
import tempfile


VERSION = 2


def colour_pdf():
    content = (
        b"1 0 0 rg 40 45 80 35 re f\n"
        b"0 0 0 rg BT /F1 20 Tf 45 95 Td (WrOS tile) Tj ET\n"
    )
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [0 << /S /r /St 4 >>] >> >>",
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 240 180] /CropBox [20 30 220 150]"
        b" /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        f"<< /Length {len(content)} >>\nstream\n".encode() + content + b"endstream",
    ]
    pdf = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, obj in enumerate(objects, 1):
        offsets.append(len(pdf))
        pdf += f"{i} 0 obj\n".encode() + obj + b"\nendobj\n"
    xref = len(pdf)
    pdf += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode()
    for offset in offsets:
        pdf += f"{offset:010d} 00000 n \n".encode()
    pdf += f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return pdf


def receive(stream, op, expected=0):
    version, reply_op, status, length = struct.unpack("<4I", stream.read(16))
    assert (version, reply_op, status) == (VERSION, op, expected), (version, reply_op, status)
    assert length <= 65_536 * 28 and (status == 0 or length == 0)
    data = stream.read(length)
    assert len(data) == length
    return data


@contextmanager
def worker(exe, path, expected=0):
    host, child = socket.socketpair()
    with host, child, path.open("rb") as source:
        host.settimeout(5)
        process = subprocess.Popen(
            [exe], stdin=source, stdout=child, stderr=subprocess.DEVNULL, cwd="/", env={}
        )
        child.close()
        try:
            with host.makefile("rb") as stream:
                host.sendall(struct.pack("<2I", VERSION, os.getpid()))
                opened = receive(stream, 0, expected)
                assert opened == (b"" if expected else struct.pack("<I", 1))
                yield process, host, stream
            host.shutdown(socket.SHUT_WR)
            assert process.wait(timeout=5) == 0
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()


def request(host, stream, op, tile=(0,) * 6):
    host.sendall(struct.pack("<9I", VERSION, op, 0, *tile))
    return receive(stream, op)


def main(exe, library, rotated, encrypted):
    with worker(exe, rotated) as (process, host, stream):
        maps = Path(f"/proc/{process.pid}/maps").read_text()
        pdfium = {line.split()[-1] for line in maps.splitlines() if "/libpdfium.so" in line}
        assert pdfium == {os.path.realpath(library)}, pdfium
        facts = request(host, stream, 1)
        left, bottom, right, top, width, height, rotation = struct.unpack_from("<6fI", facts)
        assert left < right and bottom < top and width > 0 and height > 0 and rotation == 1
        chars = list(struct.iter_unpack("<3I4f", request(host, stream, 2)))
        assert "Rotated Landscape Page" in "".join(chr(item[1]) for item in chars)
        assert sum(bool(item[2] & 2) for item in chars) > 100
        w, h = 440, round(440 * height / width)
        bitmap = request(host, stream, 3, (w, h, 0, 0, w, h))
        assert len(bitmap) == w * h * 4
        pixels = set(struct.iter_unpack("4B", bitmap))
        assert any(max(b, g, r) < 96 and a == 255 for b, g, r, a in pixels)
        assert (255, 255, 255, 255) in pixels

    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        coloured = tmp / "colour.pdf"
        coloured.write_bytes(colour_pdf())
        with worker(exe, coloured) as (_, host, stream):
            facts = request(host, stream, 1)
            assert struct.unpack_from("<6f2I", facts) == (20, 30, 220, 150, 200, 120, 0, 2)
            assert facts[32:] == b"iv"
            full = request(host, stream, 3, (200, 120, 0, 0, 200, 120))
            assert len(full) == 200 * 120 * 4
            pixels = set(struct.iter_unpack("4B", full))
            assert (0, 0, 255, 255) in pixels  # red in BGRA
            assert (0, 0, 0, 255) in pixels    # black glyphs
            x, y, w, h = 25, 60, 55, 30
            tile = request(host, stream, 3, (200, 120, x, y, w, h))
            rows = [full[(row * 200 + x) * 4 : (row * 200 + x + w) * 4] for row in range(y, y + h)]
            assert tile == b"".join(rows)

        truncated = tmp / "truncated.pdf"
        truncated.write_bytes(colour_pdf()[:48])
        oversized = tmp / "oversized.pdf"
        with oversized.open("wb") as output:
            output.write(b"%PDF-1.4\n")
            output.truncate(256 * 1024 * 1024 + 1)
        for path, status in [(truncated, 2), (encrypted, 3), (oversized, 4)]:
            with worker(exe, path, status):
                pass

    print("PDF reader smoke passed (5 cases): rotated text, cropped BGRA, truncated, password, oversized")


if __name__ == "__main__":
    # The password fixture is colour_pdf() encrypted with pypdf using the test password wros-test.
    main(Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]), Path(sys.argv[4]))
