"""Write the PDF fixtures for bench/desktop.py.

Usage: python bench/pdf_fixtures.py OUTPUT_DIR

text-300.pdf has 300 Letter pages of text and a vector table, with an outline
entry every ten pages. scanned-40.pdf has 40 pages that are each one
1700 x 2200 grayscale picture, the size of a 200 dpi scan, and no text.
Every page differs, so a renderer can't reuse one page's pixels for another.
The files are the same on every machine.
"""
import random
import sys
import zlib
from pathlib import Path


def write(objs):
    body = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, o in enumerate(objs, 1):
        offsets.append(len(body))
        body += f"{i} 0 obj\n".encode() + o + b"\nendobj\n"
    xref = len(body)
    body += f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode()
    for off in offsets:
        body += f"{off:010d} 00000 n \n".encode()
    body += f"trailer\n<< /Size {len(objs) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return bytes(body)


def stream(data, extra=""):
    z = zlib.compress(data, 6)
    return f"<< /Length {len(z)} /Filter /FlateDecode{extra} >>\nstream\n".encode() + z + b"\nendstream"


def text_pdf(count=300):
    # 1 catalog, 2 pages, 3 and 4 fonts, 5 outline root, then page and content pairs.
    objs = [b"", b"", b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>", b""]
    pages = []
    for p in range(1, count + 1):
        cmds = ["0.12 0.31 0.47 rg 36 740 540 28 re f",
                f"1 1 1 rg BT /F2 13 Tf 48 749 Td (Annual report, page {p:03d} of {count}) Tj ET", "0.1 0.1 0.1 rg"]
        for line in range(30):
            cmds.append(f"BT /F1 10 Tf 42 {708 - line * 14} Td (Section {p}.{line + 1}: operational metric "
                        f"for unit {p:03d} with token pdfpage{p:03d}row{line:02d} and some more words.) Tj ET")
        cmds.append("0.75 0.78 0.82 RG 0.5 w")
        for r in range(7):
            cmds.append(f"42 {250 - r * 24} m 560 {250 - r * 24} l S")
        for x in (42, 170, 300, 430, 560):
            cmds.append(f"{x} 250 m {x} 106 l S")
        pages.append(len(objs) + 1)
        objs.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R "
                    f"/F2 4 0 R >> >> /Contents {len(objs) + 2} 0 R >>".encode())
        objs.append(stream("\n".join(cmds).encode("latin-1")))
    first = len(objs) + 1
    chapters = count // 10
    for c in range(chapters):
        n = first + c
        prev = f" /Prev {n - 1} 0 R" if c else ""
        nxt = f" /Next {n + 1} 0 R" if c + 1 < chapters else ""
        objs.append(f"<< /Title (Chapter {c + 1}) /Parent 5 0 R{prev}{nxt} /Dest [{pages[c * 10]} 0 R /Fit] >>".encode())
    objs[0] = b"<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>"
    objs[1] = f"<< /Type /Pages /Kids [{' '.join(f'{n} 0 R' for n in pages)}] /Count {count} >>".encode()
    objs[4] = f"<< /Type /Outlines /First {first} 0 R /Last {first + chapters - 1} 0 R /Count {chapters} >>".encode()
    return write(objs)


def scanned_pdf(count=40, width=1700, height=2200):
    rng = random.Random(7)
    # Rows of paper with dark specks, and rows that look like lines of text.
    paper = [bytes(235 + rng.randrange(20) if rng.random() > 0.002 else 90 for _ in range(width)) for _ in range(16)]
    ink = [bytes(rng.choice((30, 60, 240, 245, 250)) for _ in range(width)) for _ in range(16)]
    objs = [b"", b""]
    pages = []
    for p in range(count):
        rows = []
        for y in range(height):
            text = 200 < y < height - 200 and (y // 12) % 3 == 0 and rng.random() > 0.1
            rows.append(rng.choice(ink if text else paper))
        image = len(objs) + 1
        objs.append(stream(b"".join(rows), f" /Type /XObject /Subtype /Image /Width {width} /Height {height} "
                                           "/ColorSpace /DeviceGray /BitsPerComponent 8"))
        pages.append(len(objs) + 1)
        objs.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Scan {image} 0 R "
                    f">> >> /Contents {len(objs) + 2} 0 R >>".encode())
        objs.append(stream(b"q 612 0 0 792 0 0 cm /Scan Do Q"))
    objs[0] = b"<< /Type /Catalog /Pages 2 0 R >>"
    objs[1] = f"<< /Type /Pages /Kids [{' '.join(f'{n} 0 R' for n in pages)}] /Count {count} >>".encode()
    return write(objs)


if __name__ == "__main__":
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    (out / "text-300.pdf").write_bytes(text_pdf())
    (out / "scanned-40.pdf").write_bytes(scanned_pdf())
