#!/usr/bin/env python3
"""Builds the layout check's samples (tests/stress/samples/L1-layout-check.* and L1-page-gaps.docx):
one of each problem the check finds, for tests/stress/ui/layout-check.mjs and page-gaps.mjs.

Needs python-pptx, python-docx and openpyxl:
  uv run --with python-pptx --with python-docx --with openpyxl tests/stress/gen/layout-check-samples.py
"""

from pathlib import Path

import openpyxl
from docx import Document
from docx.enum.table import WD_ROW_HEIGHT_RULE
from docx.shared import Pt
from pptx import Presentation
from pptx.dml.color import RGBColor
from pptx.util import Emu, Pt as PPt

OUT = Path(__file__).resolve().parent.parent / "samples"
PX = 9525  # EMU per pixel


def deck() -> None:
    prs = Presentation()
    prs.slide_width = Emu(1280 * PX)
    prs.slide_height = Emu(720 * PX)
    layout = prs.slide_layouts[1]  # Title and Content
    titles = ["Quarterly results", "Where the money went", "What we learned", "Next steps"]
    slides = []
    for i, text in enumerate(titles):
        s = prs.slides.add_slide(layout)
        s.shapes.title.text = text
        t = s.shapes.title
        t.left, t.top, t.width, t.height = Emu(64 * PX), Emu(40 * PX), Emu(1152 * PX), Emu(120 * PX)
        body = s.placeholders[1]
        body.left, body.top, body.width, body.height = Emu(64 * PX), Emu(190 * PX), Emu(1152 * PX), Emu(470 * PX)
        body.text = "One short point"
        slides.append(s)

    # Slide 2: far more text than its box holds, with autofit off.
    body = slides[1].placeholders[1]
    body.text_frame.auto_size = None
    body.height = Emu(200 * PX)
    body.text = "\n".join(f"Line {n} of a list that keeps going past the bottom of its box" for n in range(1, 12))
    body.text_frame._txBody.bodyPr.append(body.text_frame._txBody.bodyPr.makeelement("{http://schemas.openxmlformats.org/drawingml/2006/main}noAutofit", {}))

    # Slide 3: the title sits 14 pixels lower than on the other slides.
    slides[2].shapes.title.top = Emu(54 * PX)

    # Slide 4: two boxes 3 pixels off lining up their left edges, one in pale gray text, one in
    # a font nothing has, one in another font than the deck.
    s = slides[3]
    a = s.shapes.add_textbox(Emu(100 * PX), Emu(200 * PX), Emu(400 * PX), Emu(60 * PX))
    a.text_frame.text = "Pale gray on white"
    run = a.text_frame.paragraphs[0].runs[0]
    run.font.color.rgb = RGBColor(0xCC, 0xCC, 0xCC)
    run.font.size = PPt(18)
    b = s.shapes.add_textbox(Emu(103 * PX), Emu(300 * PX), Emu(400 * PX), Emu(60 * PX))
    b.text_frame.text = "In a font this computer lacks"
    b.text_frame.paragraphs[0].runs[0].font.name = "Writan Missing Sans"
    c = s.shapes.add_textbox(Emu(700 * PX), Emu(420 * PX), Emu(400 * PX), Emu(60 * PX))
    c.text_frame.text = "In another font than the deck"
    c.text_frame.paragraphs[0].runs[0].font.name = "Liberation Serif"
    s.placeholders[1].text = "A"
    prs.save(OUT / "L1-layout-check.pptx")


def document() -> None:
    doc = Document()
    doc.add_heading("Report", level=1)
    doc.add_paragraph("An introduction in the document's own font. " * 3)
    doc.add_heading("", level=2)
    for n in range(4):
        doc.add_paragraph(f"Paragraph {n + 1} reads like the rest of the body text and keeps to its style. " * 2)
    odd = doc.add_paragraph()
    run = odd.add_run("This paragraph alone is set in Courier New at 15 points. " * 2)
    run.font.name = "Courier New"
    run.font.size = Pt(15)
    doc.add_paragraph("And one more in the usual font. " * 3)
    doc.save(OUT / "L1-layout-check.docx")


def page_gaps() -> None:
    """Pages that are blank or end early. Tables of an exact height fill them, so the fonts hardly matter."""
    doc = Document()
    section = doc.sections[0]
    section.page_width, section.page_height = Pt(612), Pt(792)
    section.top_margin = section.bottom_margin = section.left_margin = section.right_margin = Pt(72)
    text = "This paragraph is running text that goes on over a few lines of the page, as most paragraphs in a report do. "

    def rows(*heights: int) -> None:
        table = doc.add_table(rows=len(heights), cols=2, style="Table Grid")
        for row, height in zip(table.rows, heights):
            row.height, row.height_rule = Pt(height), WD_ROW_HEIGHT_RULE.EXACTLY

    # Page 1 ends early: the short paragraphs after the table stay with the next.
    doc.add_heading("Report", level=1)
    rows(170, 170)
    for n in range(10):
        doc.add_paragraph(f"Kept {n + 1}. {text}").paragraph_format.keep_with_next = True
    doc.add_paragraph(text * 3)
    # Page 3 has only a second break, and page 4 ends at one between running text.
    doc.add_page_break()
    doc.add_page_break()
    doc.add_paragraph(text * 3)
    doc.add_page_break()
    doc.add_paragraph(text * 3)
    doc.add_page_break()
    # Page 6 is full, which leaves page 7 the empty paragraph after the table.
    rows(320, 320)
    doc.add_paragraph()
    doc.save(OUT / "L1-page-gaps.docx")


def workbook() -> None:
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "Sales"
    ws["A1"], ws["B1"] = "Month", "Total"
    ws["A2"], ws["B2"] = "January", 1200
    ws["A3"], ws["B3"] = "February", "1,350"  # a number stored as text
    ws["A4"], ws["B4"] = "Sum", "=SUM(B2:B3)"
    ws["A5"], ws["B5"] = "Gone", "=#REF!*2"  # a formula whose cell was deleted
    ws["A6"], ws["B6"] = "Order ID", "00042"  # leading zero: meant as text
    wb.save(OUT / "L1-layout-check.xlsx")


if __name__ == "__main__":
    deck()
    document()
    page_gaps()
    workbook()
