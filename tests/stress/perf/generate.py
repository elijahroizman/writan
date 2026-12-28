#!/usr/bin/env python3
"""Writes the deterministic performance corpus (standard library only)."""
import importlib.util
import io
import json
import os
import re
import struct
import sys
import zipfile
import zlib

out = os.path.join(os.path.dirname(__file__), "generated")
os.makedirs(out, exist_ok=True)

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
X = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
REL = "http://schemas.openxmlformats.org/package/2006/relationships"
OD = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"
DECL = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
P = "http://schemas.openxmlformats.org/presentationml/2006/main"
A = "http://schemas.openxmlformats.org/drawingml/2006/main"
WP = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
PIC = "http://schemas.openxmlformats.org/drawingml/2006/picture"
R_IMG = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image"
MAIN_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
PRES_CT = "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"
SLIDE_CT = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml"
MASTER_CT = "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"
LAYOUT_CT = "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"
THEME_CT = "application/vnd.openxmlformats-officedocument.theme+xml"
NOTES_CT = "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"
R_SLIDE = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide"
R_MASTER = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster"
R_LAYOUT = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout"
R_THEME = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme"
R_IMAGE = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image"


def zipped(parts):
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in parts:
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, data.encode() if isinstance(data, str) else data)
    return b.getvalue()


def types(overrides):
    d = '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>'
    o = "".join(f'<Override PartName="{p}" ContentType="{t}"/>' for p, t in overrides)
    return f'{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">{d}{o}</Types>'


def rels(items):
    r = "".join(f'<Relationship Id="{i}" Type="{t}" Target="{target}"/>' for i, t, target in items)
    return f'{DECL}<Relationships xmlns="{REL}">{r}</Relationships>'


def docx(body, sect="<w:sectPr/>"):
    return zipped([
        ("[Content_Types].xml", types([("/word/document.xml", MAIN_CT)])),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        ("word/document.xml", f'{DECL}<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}{sect}</w:body></w:document>'),
    ])


def xlsx(sheet_data, table=None):
    main = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
    sheet = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
    overrides = [("/xl/workbook.xml", main), ("/xl/worksheets/sheet1.xml", sheet)]
    parts = []
    tail = ""
    if table:
        overrides.append(("/xl/tables/table1.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"))
        parts = [
            ("xl/worksheets/_rels/sheet1.xml.rels", rels([("rId1", f"{R}/table", "../tables/table1.xml")])),
            ("xl/tables/table1.xml", table),
        ]
        tail = f'<tableParts xmlns:r="{R}" count="1"><tablePart r:id="rId1"/></tableParts>'
    return zipped(parts + [
        ("[Content_Types].xml", types(overrides)),
        ("_rels/.rels", rels([("rId1", OD, "xl/workbook.xml")])),
        ("xl/workbook.xml", f'{DECL}<workbook xmlns="{X}" xmlns:r="{R}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>'),
        ("xl/_rels/workbook.xml.rels", rels([("rId1", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet", "worksheets/sheet1.xml")])),
        ("xl/worksheets/sheet1.xml", f'{DECL}<worksheet xmlns="{X}"><sheetData>{sheet_data}</sheetData>{tail}</worksheet>'),
    ])


def para(text, page_break=False):
    br = '<w:r><w:br w:type="page"/></w:r>' if page_break else ''
    return f'<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r>{br}</w:p>'


# A long, explicit-page document. Most vocabulary repeats as in real prose, while each paragraph
# carries unique tokens so caches cannot collapse the whole measurement problem away.
vocabulary = "the quick brown fox jumps over a lazy dog while editors measure every line carefully".split()
pages = []
for page in range(300):
    for row in range(8):
        words = [vocabulary[(page * 17 + row * 5 + i) % len(vocabulary)] for i in range(18)]
        words[3] = f"token{page:03d}x{row}"
        words[11] = f"measure{page:03d}y{row}"
        pages.append(para(" ".join(words), page_break=row == 7 and page < 299))
with open(os.path.join(out, "large-document.docx"), "wb") as f:
    f.write(docx("".join(pages)))

# A normal-sized document: 6 pages, the same prose. Changes must not slow this down to speed up
# the long one.
with open(os.path.join(out, "normal-document.docx"), "wb") as f:
    f.write(docx("".join(pages[: 6 * 8])))

# The same in Arial Narrow, whose stand-in loads only for documents that use it.
with open(os.path.join(out, "narrow-document.docx"), "wb") as f:
    narrow = '<w:r><w:rPr><w:rFonts w:ascii="Arial Narrow" w:hAnsi="Arial Narrow"/></w:rPr><w:t '
    f.write(docx("".join(pages[: 6 * 8]).replace("<w:r><w:t ", narrow)))

# Normal-sized documents of the same prose in two columns of text, as a newsletter has it: columns
# of one width, and of two. Without page breaks, so the text goes on from column to column. And a
# long one with columns of two widths, where a key press can move the text of every page after it.
uneven = '<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2546"/></w:cols>'
for name, length, cols in [
    ("columns-document", 12 * 8, '<w:cols w:num="2" w:space="720"/>'),
    ("uneven-columns-document", 12 * 8, uneven),
    ("long-uneven-columns-document", len(pages), uneven),
]:
    body = "".join(pages[:length]).replace('<w:r><w:br w:type="page"/></w:r>', "")
    with open(os.path.join(out, f"{name}.docx"), "wb") as f:
        f.write(docx(body, f"<w:sectPr>{cols}</w:sectPr>"))
# The same again as a designed report has it: each page starts with a drop cap and has a table with
# text around it, every third one placed on the page, with turned text in its header cells. The
# lines are numbered and the pages have borders.
def designed():
    cap = ('<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text"/>'
           '<w:spacing w:after="0" w:line="828" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:sz w:val="96"/></w:rPr><w:t>T</w:t></w:r></w:p>')

    def cell(w, text, turned=False):
        turn = '<w:textDirection w:val="btLr"/>' if turned else ""
        return f'<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/>{turn}</w:tcPr>{para(text)}</w:tc>'

    def table(page):
        place = ('w:vertAnchor="margin" w:tblpYSpec="bottom"' if page % 3 == 2 else 'w:vertAnchor="text" w:tblpY="600"')
        rows = "<w:tr>" + "".join(cell(900, h, True) for h in ("Region", "Budget", "Actual")) + "</w:tr>"
        rows += "".join("<w:tr>" + "".join(cell(900, str(page * r + c)) for c in range(3)) + "</w:tr>" for r in range(1, 6))
        return ('<w:tbl><w:tblPr><w:tblpPr w:leftFromText="180" w:rightFromText="180" w:horzAnchor="margin" w:tblpXSpec="right" '
                f'{place}/></w:tblPr><w:tblGrid>'
                + '<w:gridCol w:w="900"/>' * 3 + f"</w:tblGrid>{rows}</w:tbl>")

    body = "".join(cap + pages[p * 8] + table(p) + "".join(pages[p * 8 + 1: p * 8 + 8]) for p in range(6))
    sides = "".join(f'<w:{s} w:val="single" w:sz="8" w:space="24" w:color="4472C4"/>' for s in ("top", "left", "bottom", "right"))
    sect = f'<w:sectPr><w:pgBorders w:offsetFrom="page">{sides}</w:pgBorders><w:lnNumType w:countBy="5" w:restart="continuous"/></w:sectPr>'
    return docx(body, sect)


with open(os.path.join(out, "designed-document.docx"), "wb") as f:
    f.write(designed())

# A normal-sized document with a SmartArt diagram on its first page, whose drawing code loads on
# demand (crates/office-word/src/view/on_demand.rs): the same 6 pages after it.
def smartart():
    a = "http://schemas.openxmlformats.org/drawingml/2006/main"
    dgm = "http://schemas.openxmlformats.org/drawingml/2006/diagram"
    wp = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
    steps = ["Plan", "Build", "Check", "Release"]
    points = '<dgm:pt modelId="0" type="doc"><dgm:prSet loTypeId="urn:microsoft.com/office/officeart/2005/8/layout/process1"/></dgm:pt>'
    points += "".join(f'<dgm:pt modelId="{i}"><dgm:t><a:bodyPr/><a:p><a:r><a:t>{s}</a:t></a:r></a:p></dgm:t></dgm:pt>' for i, s in enumerate(steps, 1))
    links = "".join(f'<dgm:cxn modelId="{10 + i}" srcId="0" destId="{i}" srcOrd="{i - 1}"/>' for i in range(1, len(steps) + 1))
    data = f'{DECL}<dgm:dataModel xmlns:dgm="{dgm}" xmlns:a="{a}"><dgm:ptLst>{points}</dgm:ptLst><dgm:cxnLst>{links}</dgm:cxnLst></dgm:dataModel>'
    drawing = (f'<w:p><w:r><w:drawing><wp:inline xmlns:wp="{wp}"><wp:extent cx="5486400" cy="1828800"/><wp:docPr id="1" name="Diagram 1"/>'
               f'<a:graphic xmlns:a="{a}"><a:graphicData uri="{dgm}"><dgm:relIds xmlns:dgm="{dgm}" r:dm="rIdData" r:lo="" r:qs="" r:cs=""/>'
               '</a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>')
    body = pages[0] + drawing + "".join(pages[1:12 * 4])
    return zipped([
        ("[Content_Types].xml", types([("/word/document.xml", MAIN_CT), ("/word/diagrams/data1.xml", "application/vnd.openxmlformats-officedocument.drawingml.diagramData+xml")])),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        ("word/_rels/document.xml.rels", rels([("rIdData", f"{R}/diagramData", "diagrams/data1.xml")])),
        ("word/document.xml", f'{DECL}<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}<w:sectPr/></w:body></w:document>'),
        ("word/diagrams/data1.xml", data),
    ])


with open(os.path.join(out, "smartart-document.docx"), "wb") as f:
    f.write(smartart())

# The same with a chart, whose drawing code loads on demand too: two series of a year's figures.
def charted():
    a = "http://schemas.openxmlformats.org/drawingml/2006/main"
    c = "http://schemas.openxmlformats.org/drawingml/2006/chart"
    wp = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
    months = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split()
    points = lambda values: f'<c:ptCount val="{len(values)}"/>' + "".join(f'<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>' for i, v in enumerate(values))
    series = "".join(
        f'<c:ser><c:idx val="{n}"/><c:order val="{n}"/><c:tx><c:v>{name}</c:v></c:tx><c:cat><c:strLit>{points(months)}</c:strLit></c:cat>'
        f'<c:val><c:numLit><c:formatCode>#,##0</c:formatCode>{points([(m * 37 + n * 53) % 90 * 100 + 1000 for m in range(12)])}</c:numLit></c:val></c:ser>'
        for n, name in enumerate(["Budget", "Actual"]))
    chart = (f'{DECL}<c:chartSpace xmlns:c="{c}" xmlns:a="{a}"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{series}'
             '<c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx>'
             '<c:valAx><c:axId val="2"/><c:axPos val="l"/><c:majorGridlines/><c:crossAx val="1"/></c:valAx></c:plotArea><c:legend><c:legendPos val="b"/></c:legend></c:chart></c:chartSpace>')
    drawing = (f'<w:p><w:r><w:drawing><wp:inline xmlns:wp="{wp}"><wp:extent cx="5486400" cy="2743200"/><wp:docPr id="1" name="Chart 1"/>'
               f'<a:graphic xmlns:a="{a}"><a:graphicData uri="{c}"><c:chart xmlns:c="{c}" r:id="rIdChart"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>')
    body = pages[0] + drawing + "".join(pages[1:12 * 4])
    return zipped([
        ("[Content_Types].xml", types([("/word/document.xml", MAIN_CT), ("/word/charts/chart1.xml", "application/vnd.openxmlformats-officedocument.drawingml.chart+xml")])),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        ("word/_rels/document.xml.rels", rels([("rIdChart", f"{R}/chart", "charts/chart1.xml")])),
        ("word/document.xml", f'{DECL}<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}<w:sectPr/></w:body></w:document>'),
        ("word/charts/chart1.xml", chart),
    ])


with open(os.path.join(out, "chart-document.docx"), "wb") as f:
    f.write(charted())

# A normal-sized document with equations: the same 6 pages, with a display equation after every
# few paragraphs and an inline one in others. Half are Word's own Office Math, half Writan's LaTeX
# equations (a content control tagged with the LaTeX), so both ways of drawing them are measured.
M = "http://schemas.openxmlformats.org/officeDocument/2006/math"


def mr(t):
    return f"<m:r><m:t>{t}</m:t></m:r>"


OMML_SAMPLES = [
    f"<m:f><m:num>{mr('a+b')}</m:num><m:den>{mr('c')}</m:den></m:f>",
    f"<m:nary><m:naryPr><m:chr m:val=\"\u2211\"/></m:naryPr><m:sub>{mr('i=1')}</m:sub><m:sup>{mr('n')}</m:sup><m:e><m:sSup><m:e>{mr('i')}</m:e><m:sup>{mr('2')}</m:sup></m:sSup></m:e></m:nary>",
    f"{mr('x=')}<m:f><m:num>{mr('-b\u00b1')}<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e><m:sSup><m:e>{mr('b')}</m:e><m:sup>{mr('2')}</m:sup></m:sSup>{mr('-4ac')}</m:e></m:rad></m:num><m:den>{mr('2a')}</m:den></m:f>",
    f"<m:d><m:e><m:m><m:mr><m:e>{mr('a')}</m:e><m:e>{mr('b')}</m:e></m:mr><m:mr><m:e>{mr('c')}</m:e><m:e>{mr('d')}</m:e></m:mr></m:m></m:e></m:d>",
]
LATEX_SAMPLES = [
    (r"\frac{a+b}{c}", "a+bc"),
    (r"\sum_{i=1}^{n} i^2", "i=1ni2"),
    (r"x=\frac{-b\pm\sqrt{b^2-4ac}}{2a}", "x=-b\u00b1b2-4ac2a"),
    (r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", "abcd"),
]


def equation(n, display):
    k = (n // 2) % 4
    math = f'<m:oMath xmlns:m="{M}">{OMML_SAMPLES[k]}</m:oMath>'
    if display:
        math = f'<m:oMathPara xmlns:m="{M}">{math}</m:oMathPara>'
    if n % 2 == 0:
        return math
    latex, fp = LATEX_SAMPLES[k]
    spec = {"v": 1, "latex": latex, "display": display, "fontSizePt": 11, "color": "#000000", "w": 90, "h": 40, "f": fp}
    tag = "writan:latex:" + json.dumps(spec, separators=(",", ":"))
    tag = tag.replace("&", "&amp;").replace('"', "&quot;").replace("<", "&lt;")
    return f'<w:sdt><w:sdtPr><w:tag w:val="{tag}"/></w:sdtPr><w:sdtContent>{math}</w:sdtContent></w:sdt>'


eq_paras = []
n = 0
for i, p in enumerate(pages[: 6 * 8]):
    eq_paras.append(p)
    if i % 3 == 1:
        eq_paras.append(f"<w:p>{equation(n, True)}</w:p>")
        n += 1
    elif i % 3 == 2:
        eq_paras.append(f'<w:p><w:r><w:t xml:space="preserve">So the term </w:t></w:r>{equation(n, False)}<w:r><w:t xml:space="preserve"> follows from the line above.</w:t></w:r></w:p>')
        n += 1
with open(os.path.join(out, "equations-document.docx"), "wb") as f:
    f.write(docx("".join(eq_paras)))

# The same text with text boxes and shapes: every page has some that text goes around, and one over it.
WPS = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape"


def text_box(i, wrap):
    x, w, h = (3_600_000, 2_200_000, 1_100_000) if wrap == "Square" else (-300_000, 1_300_000, 400_000)
    side = ' wrapText="bothSides"' if wrap == "Square" else ""
    text = f"Note {i}: this box has a border, a fill and a few lines of text of its own."
    return (
        f'<w:p><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distL="114300" distR="114300" relativeHeight="{i}" behindDoc="0">'
        f'<wp:positionH relativeFrom="column"><wp:posOffset>{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>100000</wp:posOffset></wp:positionV>'
        f'<wp:extent cx="{w}" cy="{h}"/><wp:wrap{wrap}{side}/><wp:docPr id="{i}" name="Box {i}"/>'
        f'<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="{WPS}"><wps:wsp xmlns:wps="{WPS}"><wps:cNvSpPr txBox="1"/>'
        f'<wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="EAF1DD"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="4F6228"/></a:solidFill></a:ln></wps:spPr>'
        f'<wps:txbx><w:txbxContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>'
    )


box_paras = []
for i, p in enumerate(pages[: 6 * 8]):
    if i % 3 == 1:
        box_paras.append(text_box(i, "None" if i % 9 == 4 else "Square"))
    box_paras.append(p)
with open(os.path.join(out, "text-boxes-document.docx"), "wb") as f:
    f.write(docx("".join(box_paras)))

# The same with gradients and shadows on the boxes, for typing in one and moving it.
plain = '<a:solidFill><a:srgbClr val="EAF1DD"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="4F6228"/></a:solidFill></a:ln>'
rich = (
    '<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FFFFFF"/></a:gs><a:gs pos="100000"><a:srgbClr val="C6D9F0"/></a:gs></a:gsLst><a:lin ang="5400000"/></a:gradFill>'
    '<a:ln w="9525"><a:solidFill><a:srgbClr val="1F497D"/></a:solidFill></a:ln>'
    '<a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000"><a:srgbClr val="000000"><a:alpha val="40000"/></a:srgbClr></a:outerShdw></a:effectLst>'
)
with open(os.path.join(out, "drawings-document.docx"), "wb") as f:
    f.write(docx("".join(box_paras).replace(plain, rich)))

# A newsletter of six pages: a title across the page and two columns under it, with a picture box beside
# the title, one between the columns of each page, and figures in one column.
def newsletter():
    column = '<wp:positionH relativeFrom="column"><wp:posOffset>3600000</wp:posOffset></wp:positionH>'
    paragraph = '<wp:positionV relativeFrom="paragraph"><wp:posOffset>100000</wp:posOffset></wp:positionV>'

    def box(i, across, down, wrap="Square"):
        placed = text_box(i, "Square").replace(column, across).replace(paragraph, down)
        return placed.replace('<wp:wrapSquare wrapText="bothSides"/>', f"<wp:wrap{wrap}/>") if wrap != "Square" else placed

    def at(axis, what, align):
        return f'<wp:position{axis} relativeFrom="{what}"><wp:align>{align}</wp:align></wp:position{axis}>'

    end = '<w:p><w:pPr><w:sectPr><w:type w:val="continuous"/></w:sectPr></w:pPr></w:p>'
    body = [*pages[:3], end, box(900, at("H", "margin", "right"), at("V", "margin", "top"))]
    for i, p in enumerate(pages[: 11 * 8]):
        if i % 16 == 4:
            body.append(box(901 + i, at("H", "page", "center"), at("V", "page", "center")))
        elif i % 16 == 12:
            body.append(box(901 + i, column.replace("3600000", "0"), paragraph, "TopAndBottom"))
        body.append(p)
    return "".join(body).replace('<w:r><w:br w:type="page"/></w:r>', "")


with open(os.path.join(out, "newsletter-document.docx"), "wb") as f:
    f.write(docx(newsletter(), '<w:sectPr><w:type w:val="continuous"/><w:cols w:num="2" w:space="720"/></w:sectPr>'))

# A short report. Typing in its heading also exercises repainting a page full of cells and borders.
borders = ''.join(f'<w:{side} w:val="single" w:sz="4" w:color="888888"/>' for side in ('top', 'bottom', 'left', 'right', 'insideH', 'insideV'))
grid = '<w:gridCol w:w="2100"/>' * 4
entries = [('Project', 'Planned', 'Actual', 'Remaining')] + [(f'Project {i}', '5000', str(100 * i), str(5000 - 100 * i)) for i in range(1, 21)]
rows = ''.join('<w:tr>' + ''.join(f'<w:tc>{para(cell)}</w:tc>' for cell in entry) + '</w:tr>' for entry in entries)
table = f'<w:tbl><w:tblPr><w:tblBorders>{borders}</w:tblBorders></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>'
with open(os.path.join(out, "table-document.docx"), "wb") as f:
    f.write(docx(para('Quarterly budget') + table + para('Notes') + '<w:p><w:r><w:br w:type="page"/></w:r></w:p>' + para('Appendix')))

# Navigate a table and split paragraphs with the rest of a long report still open.
with open(os.path.join(out, "table-report.docx"), "wb") as f:
    f.write(docx(table + "".join(pages)))

# One missing result triggers recalculation. The other rows have stale or usable results.
rows = ['<row r="1"><c r="A1"><f>1+1</f></c></row>']
for r in range(2, 20001):
    formula = "1/0" if r % 2 == 0 else "1+2"
    rows.append(f'<row r="{r}"><c r="A{r}"><f>{formula}</f><v>{r}</v></c></row>')
with open(os.path.join(out, "cached-formulas.xlsx"), "wb") as f:
    f.write(xlsx("".join(rows)))

# A multi-page table document (1,000 rows x 6 columns = 6,000 cells, exceeding flow::Cache's
# 4,096-entry cap, with periodic vertical merges) to exercise incremental single-cell relayout,
# pagination preservation, row-indexed paint/hit-test, and numbering shortcuts in documents
# containing large tables.
big_grid = '<w:gridCol w:w="1550"/>' * 6
big_rows = []
for r in range(1000):
    cells = []
    for c in range(6):
        if c == 0 and r % 60 == 25:
            tc_pr = '<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>'
            txt = f'Group {r // 60 + 1}'
        elif c == 0 and r % 60 in (26, 27):
            tc_pr = '<w:tcPr><w:vMerge/></w:tcPr>'
            txt = ''
        else:
            tc_pr = ''
            txt = f'Row {r + 1:03d} Column {c + 1}' if c == 0 else f'Amount {r * 7 + c}'
        cells.append(f'<w:tc>{tc_pr}{para(txt)}</w:tc>')
    big_rows.append('<w:tr>' + ''.join(cells) + '</w:tr>')
big_table = f'<w:tbl><w:tblPr><w:tblBorders>{borders}</w:tblBorders></w:tblPr><w:tblGrid>{big_grid}</w:tblGrid>{"".join(big_rows)}</w:tbl>'
with open(os.path.join(out, "large-table-document.docx"), "wb") as f:
    f.write(docx(para('Annual Ledger') + big_table + para('End of ledger')))

# A contract as the World Bank writes them: about 15 pages of clauses in one table, a row a clause,
# most of which go on on the next page, with a heading row on each and a few as long as a page.
clause_rows = ['<w:tr><w:trPr><w:tblHeader/></w:trPr>' + ''.join(f'<w:tc>{para(t)}</w:tc>' for t in ('No.', 'Clause', 'Text')) + '</w:tr>']
prose = [p.replace('<w:r><w:br w:type="page"/></w:r>', '') for p in pages]
at = 0
for r in range(48):
    n = 1 if r < 6 else 30 if r % 20 == 13 else 3 + r % 5
    clause_rows.append(f'<w:tr><w:tc>{para(str(r + 1))}</w:tc><w:tc>{para(f"Clause heading {r + 1}")}</w:tc><w:tc>{"".join(prose[at:at + n])}</w:tc></w:tr>')
    at += n
clauses = ''.join(f'<w:gridCol w:w="{w}"/>' for w in (700, 2000, 6300))
clauses = f'<w:tbl><w:tblPr><w:tblBorders>{borders}</w:tblBorders></w:tblPr><w:tblGrid>{clauses}</w:tblGrid>{"".join(clause_rows)}</w:tbl>'
with open(os.path.join(out, "tall-rows-document.docx"), "wb") as f:
    f.write(docx(para('Conditions of contract') + clauses + para('End of conditions')))


def build_comments_document(num_threads=300):
    """A 40-page Word document with 300 comment threads and 100 replies (400 comments total)."""
    W14 = "http://schemas.microsoft.com/office/word/2010/wordml"
    W15 = "http://schemas.microsoft.com/office/word/2012/wordml"
    W16CID = "http://schemas.microsoft.com/office/word/2016/wordml/cid"
    W16CEX = "http://schemas.microsoft.com/office/word/2018/wordml/cex"
    MC = "http://schemas.openxmlformats.org/markup-compatibility/2006"
    COMMENTS_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"
    COMMENTS_EX_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml"
    COMMENTS_IDS_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsIds+xml"
    COMMENTS_CEX_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtensible+xml"
    COMMENTS_REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments"
    COMMENTS_EX_REL = "http://schemas.microsoft.com/office/2011/relationships/commentsExtended"
    COMMENTS_IDS_REL = "http://schemas.microsoft.com/office/2016/09/relationships/commentsIds"
    COMMENTS_CEX_REL = "http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible"

    body_paras = [
        f'<w:p w14:paraId="00000001"><w:r><w:t xml:space="preserve">Overview paragraph without comments used for baseline typing and relocation checks across the review draft.</w:t></w:r></w:p>'
    ]
    comments_xml = []
    comments_ex_xml = []
    comments_ids_xml = []
    comments_ext_xml = []

    next_id = 0
    reply_seq = 0
    for i in range(1, num_threads + 1):
        p_id = f"{i + 1:08X}"
        cid = str(next_id)
        next_id += 1
        c_para_id = f"{0x10000 + i:08X}"
        c_durable = f"{0x20000 + i:08X}"
        resolved = "1" if i % 15 == 0 else "0"
        words = [vocabulary[(i * 13 + w * 7) % len(vocabulary)] for w in range(14)]
        lead = " ".join(words[:5])
        target = f"review{i:03d} clause"
        tail = " ".join(words[5:])
        page_break = '<w:r><w:br w:type="page"/></w:r>' if (i % 8 == 0 and i < num_threads) else ""

        reply_start = ""
        reply_end = ""
        if i % 3 == 0:
            rid = str(next_id)
            next_id += 1
            r_para_id = f"{0x30000 + reply_seq:08X}"
            r_durable = f"{0x40000 + reply_seq:08X}"
            reply_seq += 1
            reply_start = f'<w:commentRangeStart w:id="{rid}"/>'
            reply_end = f'<w:commentRangeEnd w:id="{rid}"/><w:r><w:commentReference w:id="{rid}"/></w:r>'
            comments_xml.append(
                f'<w:comment w:id="{rid}" w:author="Editor" w:date="2026-01-12T11:30:00Z" w:initials="ED">'
                f'<w:p w14:paraId="{r_para_id}"><w:r><w:t>Follow-up reply for item {i:03d}.</w:t></w:r></w:p>'
                '</w:comment>'
            )
            comments_ex_xml.append(f'<w15:commentEx w15:paraId="{r_para_id}" w15:paraIdParent="{c_para_id}" w15:done="{resolved}"/>')
            comments_ids_xml.append(f'<w16cid:commentId w16cid:paraId="{r_para_id}" w16cid:durableId="{r_durable}"/>')
            comments_ext_xml.append(f'<w16cex:commentExtensible w16cex:durableId="{r_durable}" w16cex:dateUtc="2026-01-12T11:30:00Z"/>')

        body_paras.append(
            f'<w:p w14:paraId="{p_id}">'
            f'<w:r><w:t xml:space="preserve">Section {i:03d} {lead} </w:t></w:r>'
            f'<w:commentRangeStart w:id="{cid}"/>{reply_start}'
            f'<w:r><w:t xml:space="preserve">{target}</w:t></w:r>'
            f'<w:commentRangeEnd w:id="{cid}"/><w:r><w:commentReference w:id="{cid}"/></w:r>{reply_end}'
            f'<w:r><w:t xml:space="preserve"> {tail}.</w:t></w:r>{page_break}'
            '</w:p>'
        )
        comments_xml.append(
            f'<w:comment w:id="{cid}" w:author="Reviewer" w:date="2026-01-12T10:00:00Z" w:initials="RV">'
            f'<w:p w14:paraId="{c_para_id}"><w:r><w:t>Review note {i:03d}: verify wording and metrics.</w:t></w:r></w:p>'
            '</w:comment>'
        )
        comments_ex_xml.append(f'<w15:commentEx w15:paraId="{c_para_id}" w15:done="{resolved}"/>')
        comments_ids_xml.append(f'<w16cid:commentId w16cid:paraId="{c_para_id}" w16cid:durableId="{c_durable}"/>')
        comments_ext_xml.append(f'<w16cex:commentExtensible w16cex:durableId="{c_durable}" w16cex:dateUtc="2026-01-12T10:00:00Z"/>')

    # Add 19 trailing uncommented paragraphs so total body is 320 paragraphs (40 pages).
    for j in range(19):
        p_id = f"{num_threads + 2 + j:08X}"
        body_paras.append(
            f'<w:p w14:paraId="{p_id}"><w:r><w:t xml:space="preserve">Appendix note {j + 1}: additional prose without comments at the end of the review document.</w:t></w:r></w:p>'
        )

    return zipped([
        (
            "[Content_Types].xml",
            types([
                ("/word/document.xml", MAIN_CT),
                ("/word/comments.xml", COMMENTS_CT),
                ("/word/commentsExtended.xml", COMMENTS_EX_CT),
                ("/word/commentsIds.xml", COMMENTS_IDS_CT),
                ("/word/commentsExtensible.xml", COMMENTS_CEX_CT),
            ]),
        ),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        (
            "word/_rels/document.xml.rels",
            rels([
                ("rId1", COMMENTS_REL, "comments.xml"),
                ("rId2", COMMENTS_EX_REL, "commentsExtended.xml"),
                ("rId3", COMMENTS_IDS_REL, "commentsIds.xml"),
                ("rId4", COMMENTS_CEX_REL, "commentsExtensible.xml"),
            ]),
        ),
        (
            "word/document.xml",
            f'{DECL}<w:document xmlns:w="{W}" xmlns:w14="{W14}" xmlns:r="{R}" xmlns:mc="{MC}" mc:Ignorable="w14"><w:body>{"".join(body_paras)}<w:sectPr/></w:body></w:document>',
        ),
        (
            "word/comments.xml",
            f'{DECL}<w:comments xmlns:w="{W}" xmlns:w14="{W14}" xmlns:mc="{MC}" mc:Ignorable="w14">{"".join(comments_xml)}</w:comments>',
        ),
        (
            "word/commentsExtended.xml",
            f'{DECL}<w15:commentsEx xmlns:w15="{W15}" xmlns:mc="{MC}" mc:Ignorable="w15">{"".join(comments_ex_xml)}</w15:commentsEx>',
        ),
        (
            "word/commentsIds.xml",
            f'{DECL}<w16cid:commentsIds xmlns:w16cid="{W16CID}" xmlns:mc="{MC}" mc:Ignorable="w16cid">{"".join(comments_ids_xml)}</w16cid:commentsIds>',
        ),
        (
            "word/commentsExtensible.xml",
            f'{DECL}<w16cex:commentsExtensible xmlns:w16cex="{W16CEX}" xmlns:mc="{MC}" mc:Ignorable="w16cex">{"".join(comments_ext_xml)}</w16cex:commentsExtensible>',
        ),
    ])


with open(os.path.join(out, "comments-document.docx"), "wb") as f:
    f.write(build_comments_document())


def build_numbered_contract():
    """A 40-clause contract, numbered 1. / 1.1 / (a) through its paragraph styles, with a
    cross-reference in every tenth paragraph."""
    levels = [("1", "decimal", "%1."), ("2", "decimal", "%1.%2"), ("3", "lowerLetter", "(%3)")]
    styles = "".join(
        f'<w:style w:type="paragraph" w:styleId="Level{n}"><w:name w:val="Level {n}"/><w:pPr><w:numPr><w:ilvl w:val="{int(n) - 1}"/><w:numId w:val="1"/></w:numPr></w:pPr></w:style>'
        for n, _, _ in levels
    )
    numbering = "".join(
        f'<w:lvl w:ilvl="{int(n) - 1}"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:pStyle w:val="Level{n}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{int(n) * 709}" w:hanging="709"/></w:pPr></w:lvl>'
        for n, fmt, text in levels
    )
    body = []
    for clause in range(40):
        for k, level in enumerate([1, 2, 2, 3, 3, 3, 2, 2, 3, 3]):
            i = clause * 10 + k
            text = f"Clause text {i + 1:03d} sets out what each party must do and by when, in one sentence."
            ref = ""
            if k == 6:
                char = lambda kind: f'<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>'
                ref = f'{char("begin")}<w:r><w:instrText xml:space="preserve"> REF _Ref{(i * 7) % 400} \\r \\h </w:instrText></w:r>{char("separate")}<w:r><w:t>?</w:t></w:r>{char("end")}'
            body.append(
                f'<w:p><w:pPr><w:pStyle w:val="Level{level}"/></w:pPr><w:bookmarkStart w:id="{i}" w:name="_Ref{i}"/><w:r><w:t xml:space="preserve">{text} </w:t></w:r><w:bookmarkEnd w:id="{i}"/>{ref}</w:p>'
            )
    part = "application/vnd.openxmlformats-officedocument.wordprocessingml"
    return zipped([
        ("[Content_Types].xml", types([("/word/document.xml", f"{part}.document.main+xml"), ("/word/styles.xml", f"{part}.styles+xml"), ("/word/numbering.xml", f"{part}.numbering+xml")])),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        ("word/_rels/document.xml.rels", rels([("rId1", f"{R}/styles", "styles.xml"), ("rId2", f"{R}/numbering", "numbering.xml")])),
        ("word/styles.xml", f'{DECL}<w:styles xmlns:w="{W}">{styles}</w:styles>'),
        ("word/numbering.xml", f'{DECL}<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>{numbering}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>'),
        ("word/document.xml", f'{DECL}<w:document xmlns:w="{W}"><w:body>{"".join(body)}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>'),
    ])


with open(os.path.join(out, "numbered-contract.docx"), "wb") as f:
    f.write(build_numbered_contract())


def build_contents_document():
    """A 300-page report with a contents entry, linked and with its page number, for each of its
    360 headings."""
    char = lambda kind: f'<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>'
    code = lambda text: f'<w:r><w:instrText xml:space="preserve"> {text} </w:instrText></w:r>'
    words = "The committee reviewed the figures for the period and agreed the next steps with each of the teams involved. "
    entries, body = [], []
    for i in range(360):
        level = 1 if i % 6 == 0 else 2
        title = f"Section {i + 1} of the report"
        start = char("begin") + code('TOC \\o "1-3" \\h \\z \\u') + char("separate") if i == 0 else ""
        page = f'{char("begin")}{code(f"PAGEREF _Toc{1000 + i} " + chr(92) + "h")}{char("separate")}<w:r><w:t>{i}</w:t></w:r>{char("end")}'
        entries.append(
            f'<w:p><w:pPr><w:pStyle w:val="TOC{level}"/><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="9016"/></w:tabs></w:pPr>{start}<w:hyperlink w:anchor="_Toc{1000 + i}" w:history="1"><w:r><w:t>{title}</w:t></w:r><w:r><w:tab/></w:r>{page}</w:hyperlink></w:p>'
        )
        body.append(
            f'<w:p><w:pPr><w:pStyle w:val="Heading{level}"/></w:pPr><w:bookmarkStart w:id="{i}" w:name="_Toc{1000 + i}"/><w:r><w:t>{title}</w:t></w:r><w:bookmarkEnd w:id="{i}"/></w:p>'
        )
        body += [f'<w:p><w:r><w:t xml:space="preserve">{words * 6}</w:t></w:r></w:p>' for _ in range(6)]
    styles = '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="160"/></w:pPr><w:rPr><w:sz w:val="22"/></w:rPr></w:style>'
    for n in (1, 2):
        styles += f'<w:style w:type="paragraph" w:styleId="Heading{n}"><w:name w:val="heading {n}"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:outlineLvl w:val="{n - 1}"/></w:pPr><w:rPr><w:b/></w:rPr></w:style>'
        styles += f'<w:style w:type="paragraph" w:styleId="TOC{n}"><w:name w:val="toc {n}"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="{220 * (n - 1)}"/></w:pPr></w:style>'
    part = "application/vnd.openxmlformats-officedocument.wordprocessingml"
    return zipped([
        ("[Content_Types].xml", types([("/word/document.xml", f"{part}.document.main+xml"), ("/word/styles.xml", f"{part}.styles+xml")])),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        ("word/_rels/document.xml.rels", rels([("rId1", f"{R}/styles", "styles.xml")])),
        ("word/styles.xml", f'{DECL}<w:styles xmlns:w="{W}">{styles}</w:styles>'),
        ("word/document.xml", f'{DECL}<w:document xmlns:w="{W}"><w:body>{"".join(entries)}<w:p>{char("end")}</w:p>{"".join(body)}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>'),
    ])


with open(os.path.join(out, "contents-document.docx"), "wb") as f:
    f.write(build_contents_document())


def build_running_heads_document():
    """A 40-page manual whose headers name each page's chapter and section (STYLEREF), with page
    numbers led by the chapter's ("2-7") and counted in each section (SECTIONPAGES); its front
    matter is numbered in Roman numerals. Some text is highlighted, raised, spaced or widened."""
    HDR_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"
    HDR_REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header"
    char = lambda kind: f'<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>'
    field = lambda code, shown: (
        f'{char("begin")}<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>{char("separate")}'
        f'<w:r><w:t>{shown}</w:t></w:r>{char("end")}'
    )
    header = (
        f'{DECL}<w:hdr xmlns:w="{W}"><w:p><w:pPr><w:tabs><w:tab w:val="center" w:pos="4513"/><w:tab w:val="right" w:pos="9026"/></w:tabs></w:pPr>'
        f'{field("STYLEREF 1 \\n", "1")}<w:r><w:t xml:space="preserve"> </w:t></w:r>{field("STYLEREF \"heading 1\"", "Chapter")}'
        f'<w:r><w:tab/></w:r>{field("STYLEREF \"heading 2\" \\l", "Section")}'
        f'<w:r><w:tab/><w:t xml:space="preserve">Page </w:t></w:r>{field("PAGE", "1")}<w:r><w:t xml:space="preserve"> of </w:t></w:r>{field("SECTIONPAGES", "1")}</w:p></w:hdr>'
    )
    looks = ['<w:highlight w:val="yellow"/>', '<w:position w:val="6"/>', '<w:spacing w:val="20"/>', '<w:w w:val="90"/>']
    words = "Each step of the procedure is checked against the manual before the next one starts, and any change is recorded. "
    body = []
    for chapter in range(1, 6):
        body.append(f'<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:pageBreakBefore/></w:pPr><w:r><w:t>Chapter {chapter} of the manual</w:t></w:r></w:p>')
        for section in range(1, 7):
            body.append(f'<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Procedure {chapter}.{section}</w:t></w:r></w:p>')
            for k in range(5):
                look = looks[(chapter + section + k) % len(looks)]
                body.append(
                    f'<w:p><w:r><w:t xml:space="preserve">{words * 2}</w:t></w:r><w:r><w:rPr>{look}</w:rPr><w:t xml:space="preserve">Step {chapter}.{section}.{k + 1} </w:t></w:r>'
                    f'<w:r><w:t xml:space="preserve">{words * 2}</w:t></w:r></w:p>'
                )
    head = '<w:headerReference w:type="default" r:id="rId2"/>'
    page = '<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708"/>'
    front = (
        '<w:p><w:r><w:t>Operations manual</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">' + words * 30 + '</w:t></w:r></w:p>'
        f'<w:p><w:pPr><w:sectPr>{head}{page}<w:pgNumType w:fmt="lowerRoman" w:start="1"/></w:sectPr></w:pPr></w:p>'
    )
    styles = '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="160"/></w:pPr><w:rPr><w:sz w:val="22"/></w:rPr></w:style>'
    for n in (1, 2):
        numbering = f'<w:numPr><w:ilvl w:val="{n - 1}"/><w:numId w:val="1"/></w:numPr>'
        styles += f'<w:style w:type="paragraph" w:styleId="Heading{n}"><w:name w:val="heading {n}"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/>{numbering}<w:outlineLvl w:val="{n - 1}"/></w:pPr><w:rPr><w:b/></w:rPr></w:style>'
    numbering = (
        f'{DECL}<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0">'
        '<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="Heading1"/><w:lvlText w:val="%1"/></w:lvl>'
        '<w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="Heading2"/><w:lvlText w:val="%1.%2"/></w:lvl>'
        '</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>'
    )
    part = "application/vnd.openxmlformats-officedocument.wordprocessingml"
    sect = f'<w:sectPr>{head}{page}<w:pgNumType w:start="1" w:chapStyle="1" w:chapSep="hyphen"/></w:sectPr>'
    return zipped([
        ("[Content_Types].xml", types([
            ("/word/document.xml", f"{part}.document.main+xml"),
            ("/word/styles.xml", f"{part}.styles+xml"),
            ("/word/numbering.xml", f"{part}.numbering+xml"),
            ("/word/header1.xml", HDR_CT),
        ])),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        ("word/_rels/document.xml.rels", rels([("rId1", f"{R}/styles", "styles.xml"), ("rId2", HDR_REL, "header1.xml"), ("rId3", f"{R}/numbering", "numbering.xml")])),
        ("word/styles.xml", f'{DECL}<w:styles xmlns:w="{W}">{styles}</w:styles>'),
        ("word/numbering.xml", numbering),
        ("word/header1.xml", header),
        ("word/document.xml", f'{DECL}<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{front}{"".join(body)}{sect}</w:body></w:document>'),
    ])


with open(os.path.join(out, "running-heads.docx"), "wb") as f:
    f.write(build_running_heads_document())


def build_annotated_report():
    """A ~60-page Word report with headers (PAGE/NUMPAGES), footers, 25 footnotes, 25 endnotes,
    80 comment threads, and repeated searchable terms for exercising windowed marks, cached
    header/footer/note story flows, and endnote pagination reuse."""
    W14 = "http://schemas.microsoft.com/office/word/2010/wordml"
    MC = "http://schemas.openxmlformats.org/markup-compatibility/2006"
    HDR_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"
    FTR_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"
    FN_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"
    EN_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml"
    COMMENTS_CT = "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"
    HDR_REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header"
    FTR_REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer"
    FN_REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes"
    EN_REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes"
    COMMENTS_REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments"

    header_xml = (
        f'{DECL}<w:hdr xmlns:w="{W}">'
        '<w:p><w:r><w:t xml:space="preserve">Quarterly Operations Report — Page </w:t></w:r>'
        '<w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>'
        '<w:r><w:t xml:space="preserve"> of </w:t></w:r>'
        '<w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>60</w:t></w:r></w:fldSimple></w:p>'
        '</w:hdr>'
    )
    footer_xml = (
        f'{DECL}<w:ftr xmlns:w="{W}">'
        '<w:p><w:r><w:t>Internal review copy — Finance and Operations Division</w:t></w:r></w:p>'
        '<w:p><w:r><w:t>All quarterly review metrics verified against audited ledgers.</w:t></w:r></w:p>'
        '</w:ftr>'
    )

    footnotes_xml = []
    for k in range(1, 26):
        footnotes_xml.append(
            f'<w:footnote w:id="{k}">'
            f'<w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> Footnote {k}: supplementary reconciliation detail covering regional variance and quarterly review adjustments across departments.</w:t></w:r></w:p>'
            f'<w:p><w:r><w:t>Additional note {k} context documenting baseline assumptions for the forecast period.</w:t></w:r></w:p>'
            '</w:footnote>'
        )

    endnotes_xml = []
    for k in range(1, 26):
        endnotes_xml.append(
            f'<w:endnote w:id="{k}">'
            f'<w:p><w:r><w:endnoteRef/></w:r><w:r><w:t xml:space="preserve"> Endnote {k}: archival source citation and methodology appendix reference for section {k * 2} of the quarterly review report.</w:t></w:r></w:p>'
            f'<w:p><w:r><w:t>Extended citation {k} details covering audit trail verification, sampling intervals, and cross-period normalization.</w:t></w:r></w:p>'
            f'<w:p><w:r><w:t>Follow-up methodology clause {k} confirming consistency across reporting units.</w:t></w:r></w:p>'
            '</w:endnote>'
        )

    body_paras = []
    comments_xml = []
    comment_id = 0
    fn_id = 0
    en_id = 0
    for i in range(480):
        p_id = f"{i + 1:08X}"
        words = [vocabulary[(i * 11 + w * 5) % len(vocabulary)] for w in range(14)]
        lead = " ".join(words[:6])
        tail = " ".join(words[6:])
        parts = [f'<w:r><w:t xml:space="preserve">Paragraph {i + 1:03d} quarterly review {lead} </w:t></w:r>']
        if i % 6 == 2 and comment_id < 80:
            cid = str(comment_id)
            comment_id += 1
            parts.append(
                f'<w:commentRangeStart w:id="{cid}"/>'
                f'<w:r><w:t xml:space="preserve">metric clause {i + 1:03d}</w:t></w:r>'
                f'<w:commentRangeEnd w:id="{cid}"/><w:r><w:commentReference w:id="{cid}"/></w:r>'
            )
            comments_xml.append(
                f'<w:comment w:id="{cid}" w:author="Analyst" w:date="2026-01-15T09:00:00Z" w:initials="AN">'
                f'<w:p w14:paraId="{0x50000 + comment_id:08X}"><w:r><w:t>Verify metric clause {i + 1:03d} before sign-off.</w:t></w:r></w:p>'
                '</w:comment>'
            )
        else:
            parts.append(f'<w:r><w:t xml:space="preserve">metric summary {i + 1:03d}</w:t></w:r>')
        parts.append(f'<w:r><w:t xml:space="preserve"> {tail}.</w:t></w:r>')
        if i % 18 == 5 and fn_id < 25:
            fn_id += 1
            parts.append(f'<w:r><w:footnoteReference w:id="{fn_id}"/></w:r>')
        if i % 18 == 11 and en_id < 25:
            en_id += 1
            parts.append(f'<w:r><w:endnoteReference w:id="{en_id}"/></w:r>')
        if i % 8 == 7 and i < 479:
            parts.append('<w:r><w:br w:type="page"/></w:r>')
        body_paras.append(f'<w:p w14:paraId="{p_id}">{"".join(parts)}</w:p>')

    sect_pr = (
        '<w:sectPr>'
        '<w:headerReference w:type="default" r:id="rId1"/>'
        '<w:footerReference w:type="default" r:id="rId2"/>'
        '</w:sectPr>'
    )
    return zipped([
        (
            "[Content_Types].xml",
            types([
                ("/word/document.xml", MAIN_CT),
                ("/word/header1.xml", HDR_CT),
                ("/word/footer1.xml", FTR_CT),
                ("/word/footnotes.xml", FN_CT),
                ("/word/endnotes.xml", EN_CT),
                ("/word/comments.xml", COMMENTS_CT),
            ]),
        ),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        (
            "word/_rels/document.xml.rels",
            rels([
                ("rId1", HDR_REL, "header1.xml"),
                ("rId2", FTR_REL, "footer1.xml"),
                ("rId3", FN_REL, "footnotes.xml"),
                ("rId4", EN_REL, "endnotes.xml"),
                ("rId5", COMMENTS_REL, "comments.xml"),
            ]),
        ),
        (
            "word/document.xml",
            f'{DECL}<w:document xmlns:w="{W}" xmlns:w14="{W14}" xmlns:r="{R}" xmlns:mc="{MC}" mc:Ignorable="w14"><w:body>{"".join(body_paras)}{sect_pr}</w:body></w:document>',
        ),
        ("word/header1.xml", header_xml),
        ("word/footer1.xml", footer_xml),
        ("word/footnotes.xml", f'{DECL}<w:footnotes xmlns:w="{W}">{"".join(footnotes_xml)}</w:footnotes>'),
        ("word/endnotes.xml", f'{DECL}<w:endnotes xmlns:w="{W}">{"".join(endnotes_xml)}</w:endnotes>'),
        (
            "word/comments.xml",
            f'{DECL}<w:comments xmlns:w="{W}" xmlns:w14="{W14}" xmlns:mc="{MC}" mc:Ignorable="w14">{"".join(comments_xml)}</w:comments>',
        ),
    ])


with open(os.path.join(out, "annotated-report.docx"), "wb") as f:
    f.write(build_annotated_report())


def build_tracked_report():
    """A 40-page reviewed Word report: 320 paragraphs of the long document's prose, with tracked
    insertions, deletions and formatting changes by three reviewers (about 200 in all), for typing
    and moving the caret while the Tracked changes list is open."""
    authors = ["Ann Reviewer", "Bob Editor", "Cy Counsel"]
    date = "2026-11-02T10:00:00Z"
    paras = []
    for i in range(320):
        words = [vocabulary[(i * 7 + k * 3) % len(vocabulary)] for k in range(18)]
        words[4] = f"clause{i:03d}"
        head, tail = " ".join(words[:9]) + " ", " ".join(words[9:])
        a = authors[i % 3]
        rid = 1000 + i * 4
        runs = f'<w:r><w:t xml:space="preserve">{head}</w:t></w:r>'
        if i % 3 == 1:
            runs += f'<w:ins w:id="{rid}" w:author="{a}" w:date="{date}"><w:r><w:t xml:space="preserve">added term {i} </w:t></w:r></w:ins>'
        if i % 4 == 2:
            runs += f'<w:del w:id="{rid + 1}" w:author="{a}" w:date="{date}"><w:r><w:delText xml:space="preserve">old wording {i} </w:delText></w:r></w:del>'
        if i % 5 == 3:
            runs += (
                f'<w:r><w:rPr><w:b/><w:rPrChange w:id="{rid + 2}" w:author="{a}" w:date="{date}"><w:rPr/></w:rPrChange></w:rPr>'
                f'<w:t xml:space="preserve">{tail}</w:t></w:r>'
            )
        else:
            runs += f'<w:r><w:t xml:space="preserve">{tail}</w:t></w:r>'
        if i % 8 == 7 and i < 319:
            runs += '<w:r><w:br w:type="page"/></w:r>'
        paras.append(f"<w:p>{runs}</w:p>")
    return docx("".join(paras))


with open(os.path.join(out, "tracked-report.docx"), "wb") as f:
    f.write(build_tracked_report())

# A large numeric/text grid for the spreadsheet viewport and input path.
rows = []
for r in range(1, 40_001):
    cells = []
    for c in range(1, 21):
        col = chr(64 + c)
        if c == 1:
            cells.append(f'<c r="{col}{r}" t="inlineStr"><is><t>row {r}</t></is></c>')
        else:
            cells.append(f'<c r="{col}{r}"><v>{r * 97 + c}</v></c>')
    rows.append(f'<row r="{r}">{"".join(cells)}</row>')
# One with more than half a million cells.
with open(os.path.join(out, "huge-sheet.xlsx"), "wb") as f:
    f.write(xlsx("".join(rows)))
del rows[20_000:]
with open(os.path.join(out, "large-sheet.xlsx"), "wb") as f:
    f.write(xlsx("".join(rows)))
with open(os.path.join(out, "normal-sheet.xlsx"), "wb") as f:
    f.write(xlsx("".join(rows[:250])))
# The same with formatting inside cells, as published tables have: a bold word and a raised
# footnote mark in every row's label, and a mark in a tenth of the other cells.
mark = '<r><rPr><vertAlign val="superscript"/><sz val="11"/><rFont val="Calibri"/></rPr><t>{}</t></r>'
label = '<r><rPr><b/><sz val="11"/><rFont val="Calibri"/></rPr><t>Total </t></r><r><t>assets</t></r>'
noted = []
for r, row in enumerate(rows[:250], 1):
    row = row.replace(f"<is><t>row {r}</t></is>", f"<is>{label}{mark.format(r % 9 + 1)}</is>")
    for c in range(2 + r % 5, 21, 10):
        at, n = f"{chr(64 + c)}{r}", r * 97 + c
        row = row.replace(f'<c r="{at}"><v>{n}</v></c>', f'<c r="{at}" t="inlineStr"><is><r><t>{n}</t></r>{mark.format(2)}</is></c>')
    noted.append(row)
with open(os.path.join(out, "footnoted-sheet.xlsx"), "wb") as f:
    f.write(xlsx("".join(noted)))
# A year of a bank account's activity, the way a US bank exports it: dates, quoted amounts with
# thousands separators, and amounts that end in 0.
lines = ["Posting Date,Description,Amount,Balance"]
balance = 5000.0
for i in range(2000):
    day = 1 + i * 365 // 2000
    month = next(m for m, end in enumerate([31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334, 365], 1) if day <= end)
    start = [0, 0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][month]
    amount = 4250.0 if i % 40 == 0 else -((i * 37) % 9000) / 100 - 1
    balance += amount
    lines.append(f'{month:02}/{day - start:02}/2026,PAYEE {i % 97},{amount:.2f},"{balance:,.2f}"')
with open(os.path.join(out, "bank-export.csv"), "w", newline="") as f:
    f.write("\r\n".join(lines) + "\r\n")
# The same as a Japanese bank exports it, in Shift-JIS.
japanese = "\r\n".join(lines) + "\r\n"
for word, instead in [("Posting Date,Description,Amount,Balance", "取引日,摘要,金額,残高"), ("PAYEE", "株式会社やまと 振込")]:
    japanese = japanese.replace(word, instead)
with open(os.path.join(out, "japanese-export.csv"), "wb") as f:
    f.write(japanese.encode("cp932"))
# Ten years of a business account, 50,000 rows by 10 columns: the same kinds of fields, plus quoted
# text with commas and doubled quotes, percentages, TRUE and FALSE, and IDs that stay text.
lines = ["ID,Posting Date,Description,Category,Amount,Balance,Rate,Cleared,Reference,Note"]
balance = 5000.0
payees = ["PAYEE {}", "Grocery Store {}", '"Coffee, Inc {}"', "Rent {}", '"Said ""hi"" {}"']
for i in range(50000):
    amount = 4250.0 if i % 40 == 0 else -((i * 37) % 9000) / 100 - 1
    balance += amount
    month, day = 1 + i * 7 % 12, 1 + i * 11 % 28
    payee = payees[i % len(payees)].format(i % 97)
    cleared = "TRUE" if i % 3 else "FALSE"
    note = "" if i % 5 == 0 else "ok"
    lines.append(
        f'{100000 + i},{month:02}/{day:02}/2026,{payee},Cat{i % 20},{amount:.2f},"{balance:,.2f}",{i % 20}.5%,{cleared},{i * 7919 % 10**8:08},{note}'
    )
with open(os.path.join(out, "large-export.csv"), "w", newline="") as f:
    f.write("\r\n".join(lines) + "\r\n")
# Enough pages to exercise PDF pagination without exporting the entire 400,000-cell stress grid in CI.
with open(os.path.join(out, "print-sheet.xlsx"), "wb") as f:
    f.write(xlsx("".join(rows[:2000])))
# The same with an accent in every label, which sends the export through the whole workbook instead of
# the open one, as most published workbooks do.
with open(os.path.join(out, "print-accents-sheet.xlsx"), "wb") as f:
    f.write(xlsx("".join(rows[:2000]).replace("<t>row ", "<t>r\u00e9gion ")))


# A copied formula with mixed absolute and relative references.
rows = ['<row r="1"><c r="B1"><v>2</v></c></row>']
for r in range(2, 50002):
    formula = '<f t="shared" si="0" ref="B2:B50001">IF($A2&gt;0,$A2*B$1,0)</f>' if r == 2 else '<f t="shared" si="0"/>'
    rows.append(f'<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}">{formula}<v>{2*r}</v></c></row>')
with open(os.path.join(out, "shared.xlsx"), "wb") as f:
    f.write(xlsx("".join(rows)))

# Selecting a follower near the end of a sheet with many short shared groups.
rows = []
for r in range(1, 50001):
    group = (r - 1) // 50
    formula = (f'<f t="shared" si="{group}" ref="B{r}:B{r+49}">A{r}*2</f>'
               if r % 50 == 1 else f'<f t="shared" si="{group}"/>')
    rows.append(f'<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}">{formula}<v>{2*r}</v></c></row>')
with open(os.path.join(out, "groups.xlsx"), "wb") as f:
    f.write(xlsx("".join(rows)))

# Editing one quantity changes only that row's amount.
table = (
    f'{DECL}<table xmlns="{X}" id="1" name="Sales" displayName="Sales" ref="A1:B5001">'
    '<tableColumns count="2"><tableColumn id="1" name="Qty"/><tableColumn id="2" name="Amount"/>'
    '</tableColumns></table>'
)
rows = ['<row r="1"><c r="A1" t="str"><v>Qty</v></c><c r="B1" t="str"><v>Amount</v></c></row>']
for r in range(2, 5002):
    rows.append(f'<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}"><f>[@Qty]*2</f><v>{2*r}</v></c></row>')
with open(os.path.join(out, "structured.xlsx"), "wb") as f:
    f.write(xlsx("".join(rows), table))


# A summary for each of 50 products over 500 sales.
def sales_workbook():
    rows = ['<row r="1"><c r="A1" t="inlineStr"><is><t>Product</t></is></c>'
            '<c r="B1" t="inlineStr"><is><t>Amount</t></is></c></row>']
    for r in range(2, 502):
        product = (r - 2) % 50 + 1
        summary = ""
        if r <= 51:
            summary = (
                f'<c r="D{r}"><v>{product}</v></c>'
                f'<c r="E{r}"><f>SUMIFS(Sales[Amount],Sales[Amount],"&gt;0",Sales[Product],D{r})</f><v>10</v></c>'
                f'<c r="F{r}"><f>_xlfn.XLOOKUP(D{r},Products,Sales[Amount])</f><v>1</v></c>'
            )
        rows.append(f'<row r="{r}"><c r="A{r}"><v>{product}</v></c><c r="B{r}"><v>1</v></c>{summary}</row>')
    return zipped([
        ("[Content_Types].xml", types([
            ("/xl/workbook.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"),
            ("/xl/worksheets/sheet1.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"),
            ("/xl/tables/table1.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"),
        ])),
        ("_rels/.rels", rels([("rId1", OD, "xl/workbook.xml")])),
        ("xl/workbook.xml", f'{DECL}<workbook xmlns="{X}" xmlns:r="{R}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>'
                            '<definedNames><definedName name="Products">Sheet1!$A$2:$A$501</definedName></definedNames></workbook>'),
        ("xl/_rels/workbook.xml.rels", rels([("rId1", f"{R}/worksheet", "worksheets/sheet1.xml")])),
        ("xl/worksheets/sheet1.xml", f'{DECL}<worksheet xmlns="{X}" xmlns:r="{R}"><sheetData>{"".join(rows)}</sheetData>'
                                     '<tableParts count="1"><tablePart r:id="rId1"/></tableParts></worksheet>'),
        ("xl/worksheets/_rels/sheet1.xml.rels", rels([("rId1", f"{R}/table", "../tables/table1.xml")])),
        ("xl/tables/table1.xml", f'{DECL}<table xmlns="{X}" id="1" name="Sales" displayName="Sales" ref="A1:B501" totalsRowShown="0">'
                                 '<tableColumns count="2"><tableColumn id="1" name="Product"/><tableColumn id="2" name="Amount"/></tableColumns></table>'),
    ])


with open(os.path.join(out, "sales.xlsx"), "wb") as f:
    f.write(sales_workbook())


# 1,000 amounts with a running total, a share of the total, a rank, a count of repeats so far and
# a band from a list of 100, so every edit works out 5,000 formulas that read long ranges.
def range_workbook():
    amounts = [i * 37 % 250 + 1 for i in range(1000)]
    total, running, seen = sum(amounts), 0, {}
    rows = ['<row r="1">' + "".join(f'<c r="{c}1" t="inlineStr"><is><t>{t}</t></is></c>' for c, t in [
        ("A", "Amount"), ("B", "Running total"), ("C", "Share"), ("D", "Rank"), ("E", "Times so far"), ("F", "Band"), ("H", "From"), ("I", "Band")
    ]) + "</row>"]
    for r, amount in enumerate(amounts, 2):
        running += amount
        seen[amount] = seen.get(amount, 0) + 1
        band = f'<c r="H{r}"><v>{(r - 2) * 5}</v></c><c r="I{r}"><v>{r - 1}</v></c>' if r <= 101 else ""
        rows.append(f'<row r="{r}"><c r="A{r}"><v>{amount}</v></c>'
                    f'<c r="B{r}"><f>SUM(A$2:A{r})</f><v>{running}</v></c>'
                    f'<c r="C{r}"><f>A{r}/SUM(A$2:A$1001)</f><v>{amount / total!r}</v></c>'
                    f'<c r="D{r}"><f>RANK(A{r},A$2:A$1001)</f><v>{4 * (250 - amount) + 1}</v></c>'
                    f'<c r="E{r}"><f>COUNTIF(A$2:A{r},A{r})</f><v>{seen[amount]}</v></c>'
                    f'<c r="F{r}"><f>VLOOKUP(A{r},H$2:I$101,2,TRUE)</f><v>{amount // 5 + 1}</v></c>{band}</row>')
    return zipped([
        ("[Content_Types].xml", types([
            ("/xl/workbook.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"),
            ("/xl/worksheets/sheet1.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"),
        ])),
        ("_rels/.rels", rels([("rId1", OD, "xl/workbook.xml")])),
        ("xl/workbook.xml", f'{DECL}<workbook xmlns="{X}" xmlns:r="{R}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>'),
        ("xl/_rels/workbook.xml.rels", rels([("rId1", f"{R}/worksheet", "worksheets/sheet1.xml")])),
        ("xl/worksheets/sheet1.xml", f'{DECL}<worksheet xmlns="{X}"><sheetData>{"".join(rows)}</sheetData></worksheet>'),
    ])


with open(os.path.join(out, "ranges.xlsx"), "wb") as f:
    f.write(range_workbook())


def rgb_pixels(width, height, seed, *, png=False):
    """Generate the same gradient for PNG and TIFF, one scanline at a time."""
    # Red depends only on x, green only on y, and blue on x + y.
    red = bytes((x * 3 + seed * 37) & 0xFF for x in range(width))
    blue = bytes((i * 2 + seed * 89) & 0xFF for i in range(width + height - 1))
    row = bytearray(width * 3)
    row[0::3] = red
    raw = bytearray()
    for y in range(height):
        row[1::3] = bytes([(y * 5 + seed * 61) & 0xFF]) * width
        row[2::3] = blue[y:y + width]
        if png:
            raw.append(0)  # filter type None
        raw.extend(row)
    return raw


def make_png(width, height, seed, level=6):
    """Build a valid deterministic RGB PNG using only stdlib zlib/struct."""
    raw = rgb_pixels(width, height, seed, png=True)

    def chunk(tag, data):
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(bytes(raw), level))
        + chunk(b"IEND", b"")
    )


# ---------------------------------------------------------------------------
# 3. Multi-sheet formula-dense Excel workbook (40 sheets, ~40k formulas,
#    cross-sheet VLOOKUP, INDEX/MATCH, SUMIFS, COUNTIFS, AVERAGEIF, CF)
# ---------------------------------------------------------------------------
def build_formula_workbook():
    main_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
    sheet_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
    ws_rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"
    styles_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"
    styles_rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles"

    num_depts = 38
    rows_per_dept = 200
    num_skus = 500
    regions = ("North", "South", "East", "West")

    # Lookup table values (SKU-001 .. SKU-500)
    sku_cost = {}
    sku_margin = {}
    lookup_rows = [
        '<row r="1">'
        '<c r="A1" t="inlineStr"><is><t>SKU</t></is></c>'
        '<c r="B1" t="inlineStr"><is><t>Category</t></is></c>'
        '<c r="C1" t="inlineStr"><is><t>UnitCost</t></is></c>'
        '<c r="D1" t="inlineStr"><is><t>DiscountRate</t></is></c>'
        '</row>'
    ]
    for i in range(1, num_skus + 1):
        r = i + 1
        sku = f"SKU-{i:03d}"
        cat = f"Cat{(i % 12) + 1:02d}"
        cost = round(10.0 + ((i * 17) % 190) * 0.5, 2)
        disc = round(0.02 + ((i * 7) % 15) * 0.01, 2)
        sku_cost[sku] = cost
        sku_margin[sku] = disc
        lookup_rows.append(
            f'<row r="{r}">'
            f'<c r="A{r}" t="inlineStr"><is><t>{sku}</t></is></c>'
            f'<c r="B{r}" t="inlineStr"><is><t>{cat}</t></is></c>'
            f'<c r="C{r}"><v>{cost}</v></c>'
            f'<c r="D{r}"><v>{disc}</v></c>'
            f'</row>'
        )

    sheets = []  # (name, xml_body)
    dept_totals = []

    # Build Dept01..Dept38
    for d in range(1, num_depts + 1):
        dname = f"Dept{d:02d}"
        srows = [
            '<row r="1">'
            '<c r="A1" t="inlineStr"><is><t>ID</t></is></c>'
            '<c r="B1" t="inlineStr"><is><t>SKU</t></is></c>'
            '<c r="C1" t="inlineStr"><is><t>Region</t></is></c>'
            '<c r="D1" t="inlineStr"><is><t>Units</t></is></c>'
            '<c r="E1" t="inlineStr"><is><t>Price</t></is></c>'
            '<c r="F1" t="inlineStr"><is><t>Revenue</t></is></c>'
            '<c r="G1" t="inlineStr"><is><t>UnitCost</t></is></c>'
            '<c r="H1" t="inlineStr"><is><t>Discount</t></is></c>'
            '<c r="I1" t="inlineStr"><is><t>NetProfit</t></is></c>'
            '<c r="J1" t="inlineStr"><is><t>Status</t></is></c>'
            '</row>'
        ]
        sum_rev = 0.0
        sum_net = 0.0
        sum_north_rev = 0.0
        cnt_south_profit = 0
        east_net_sum = 0.0
        east_cnt = 0

        for idx in range(rows_per_dept):
            r = idx + 2
            sku_i = ((d * 31 + idx * 13) % num_skus) + 1
            sku = f"SKU-{sku_i:03d}"
            reg = regions[(d + idx) & 3]
            units = 5 + ((d * 11 + idx * 7) % 45)
            cost = sku_cost[sku]
            disc = sku_margin[sku]
            price = round(cost * (0.9 + ((d + idx * 3) % 9) * 0.1), 2)
            rev = units * price
            net = (rev * (1.0 - disc) - units * cost) if rev > 5000 else (rev - units * cost)
            status = "Profit" if net > 0 else "Loss"

            sum_rev += rev
            sum_net += net
            if reg == "North" and units > 10:
                sum_north_rev += rev
            if reg == "South" and status == "Profit":
                cnt_south_profit += 1
            if reg == "East":
                east_net_sum += net
                east_cnt += 1

            srows.append(
                f'<row r="{r}">'
                f'<c r="A{r}" t="inlineStr"><is><t>D{d:02d}-{idx + 1:03d}</t></is></c>'
                f'<c r="B{r}" t="inlineStr"><is><t>{sku}</t></is></c>'
                f'<c r="C{r}" t="inlineStr"><is><t>{reg}</t></is></c>'
                f'<c r="D{r}"><v>{units}</v></c>'
                f'<c r="E{r}"><v>{price}</v></c>'
                f'<c r="F{r}"><f>D{r}*E{r}</f><v>{rev:.4f}</v></c>'
                f'<c r="G{r}"><f>VLOOKUP(B{r},Lookup!$A$2:$D$501,3,FALSE)</f><v>{cost}</v></c>'
                f'<c r="H{r}"><f>INDEX(Lookup!$D$2:$D$501,MATCH(B{r},Lookup!$A$2:$A$501,0))</f><v>{disc}</v></c>'
                f'<c r="I{r}"><f>IF(F{r}&gt;5000,F{r}*(1-H{r})-D{r}*G{r},F{r}-D{r}*G{r})</f><v>{net:.4f}</v></c>'
                f'<c r="J{r}" t="str"><f>IF(I{r}&gt;0,&quot;Profit&quot;,&quot;Loss&quot;)</f><v>{status}</v></c>'
                f'</row>'
            )

        avg_east = east_net_sum / east_cnt if east_cnt else 0.0
        srows.append(
            f'<row r="203">'
            f'<c r="A203" t="inlineStr"><is><t>Totals</t></is></c>'
            f'<c r="F203"><f>SUM(F2:F201)</f><v>{sum_rev:.4f}</v></c>'
            f'<c r="I203"><f>SUM(I2:I201)</f><v>{sum_net:.4f}</v></c>'
            f'</row>'
        )
        srows.append(
            f'<row r="204">'
            f'<c r="A204" t="inlineStr"><is><t>NorthRevGt10</t></is></c>'
            f'<c r="F204"><f>SUMIFS(F2:F201,C2:C201,&quot;North&quot;,D2:D201,&quot;&gt;10&quot;)</f><v>{sum_north_rev:.4f}</v></c>'
            f'</row>'
        )
        srows.append(
            f'<row r="205">'
            f'<c r="A205" t="inlineStr"><is><t>SouthProfitCnt</t></is></c>'
            f'<c r="F205"><f>COUNTIFS(C2:C201,&quot;South&quot;,J2:J201,&quot;Profit&quot;)</f><v>{cnt_south_profit}</v></c>'
            f'</row>'
        )
        srows.append(
            f'<row r="206">'
            f'<c r="A206" t="inlineStr"><is><t>EastAvgNet</t></is></c>'
            f'<c r="F206"><f>AVERAGEIF(C2:C201,&quot;East&quot;,I2:I201)</f><v>{avg_east:.4f}</v></c>'
            f'</row>'
        )
        cf = (
            '<conditionalFormatting sqref="I2:I201">'
            '<cfRule type="cellIs" dxfId="0" priority="1" operator="lessThan"><formula>0</formula></cfRule>'
            '<cfRule type="cellIs" dxfId="1" priority="2" operator="greaterThan"><formula>2000</formula></cfRule>'
            '</conditionalFormatting>'
        )
        sheets.append((dname, f'<sheetData>{"".join(srows)}</sheetData>{cf}'))
        dept_totals.append((dname, sum_rev, sum_net, sum_north_rev, cnt_south_profit, avg_east))

    # Build Summary sheet (first sheet!)
    grand_rev = sum(t[1] for t in dept_totals)
    grand_net = sum(t[2] for t in dept_totals)
    grand_north = sum(t[3] for t in dept_totals)
    grand_south = sum(t[4] for t in dept_totals)
    summary_rows = [
        '<row r="1">'
        '<c r="A1" t="inlineStr"><is><t>Department</t></is></c>'
        '<c r="B1" t="inlineStr"><is><t>Revenue</t></is></c>'
        '<c r="C1" t="inlineStr"><is><t>NetProfit</t></is></c>'
        '<c r="D1" t="inlineStr"><is><t>NorthRevGt10</t></is></c>'
        '<c r="E1" t="inlineStr"><is><t>SouthProfitCnt</t></is></c>'
        '<c r="F1" t="inlineStr"><is><t>EastAvgNet</t></is></c>'
        '<c r="G1" t="inlineStr"><is><t>RevShare</t></is></c>'
        '<c r="H1" t="inlineStr"><is><t>MarginPct</t></is></c>'
        '</row>'
    ]
    for i, (dname, srev, snet, snorth, ssouth, seast) in enumerate(dept_totals):
        r = i + 2
        share = srev / grand_rev if grand_rev else 0.0
        mpct = snet / srev if srev else 0.0
        summary_rows.append(
            f'<row r="{r}">'
            f'<c r="A{r}" t="inlineStr"><is><t>{dname}</t></is></c>'
            f'<c r="B{r}"><f>{dname}!F203</f><v>{srev:.4f}</v></c>'
            f'<c r="C{r}"><f>{dname}!I203</f><v>{snet:.4f}</v></c>'
            f'<c r="D{r}"><f>{dname}!F204</f><v>{snorth:.4f}</v></c>'
            f'<c r="E{r}"><f>{dname}!F205</f><v>{ssouth}</v></c>'
            f'<c r="F{r}"><f>{dname}!F206</f><v>{seast:.4f}</v></c>'
            f'<c r="G{r}"><f>B{r}/$B$41</f><v>{share:.6f}</v></c>'
            f'<c r="H{r}"><f>IF(B{r}&gt;0,C{r}/B{r},0)</f><v>{mpct:.6f}</v></c>'
            f'</row>'
        )
    summary_rows.append(
        f'<row r="41">'
        f'<c r="A41" t="inlineStr"><is><t>GrandTotal</t></is></c>'
        f'<c r="B41"><f>SUM(B2:B39)</f><v>{grand_rev:.4f}</v></c>'
        f'<c r="C41"><f>SUM(C2:C39)</f><v>{grand_net:.4f}</v></c>'
        f'<c r="D41"><f>SUM(D2:D39)</f><v>{grand_north:.4f}</v></c>'
        f'<c r="E41"><f>SUM(E2:E39)</f><v>{grand_south}</v></c>'
        f'<c r="F41"><f>AVERAGE(F2:F39)</f><v>{sum(t[5] for t in dept_totals) / len(dept_totals):.4f}</v></c>'
        f'<c r="G41"><f>SUM(G2:G39)</f><v>1</v></c>'
        f'<c r="H41"><f>C41/B41</f><v>{grand_net / grand_rev:.6f}</v></c>'
        f'</row>'
    )

    all_sheets = [
        ("Summary", f'<sheetData>{"".join(summary_rows)}</sheetData>'),
        ("Lookup", f'<sheetData>{"".join(lookup_rows)}</sheetData>'),
    ] + sheets

    styles_xml = (
        f'{DECL}<styleSheet xmlns="{X}">'
        '<fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>'
        '<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>'
        '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>'
        '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
        '<cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs>'
        '<dxfs count="2">'
        '<dxf><fill><patternFill><bgColor rgb="FFFFC7CE"/></patternFill></fill></dxf>'
        '<dxf><fill><patternFill><bgColor rgb="FFC6EFCE"/></patternFill></fill></dxf>'
        '</dxfs>'
        '</styleSheet>'
    )

    sheet_entries = "".join(
        f'<sheet name="{name}" sheetId="{i + 1}" r:id="rId{i + 1}"/>'
        for i, (name, _) in enumerate(all_sheets)
    )
    wb_rels = [(f"rId{i + 1}", ws_rel, f"worksheets/sheet{i + 1}.xml") for i in range(len(all_sheets))]
    wb_rels.append(("rIdStyles", styles_rel, "styles.xml"))
    overrides = [
        ("/xl/workbook.xml", main_ct),
        ("/xl/styles.xml", styles_ct),
    ] + [(f"/xl/worksheets/sheet{i + 1}.xml", sheet_ct) for i in range(len(all_sheets))]

    parts = [
        ("[Content_Types].xml", types(overrides)),
        ("_rels/.rels", rels([("rId1", OD, "xl/workbook.xml")])),
        ("xl/workbook.xml", f'{DECL}<workbook xmlns="{X}" xmlns:r="{R}"><sheets>{sheet_entries}</sheets></workbook>'),
        ("xl/_rels/workbook.xml.rels", rels(wb_rels)),
        ("xl/styles.xml", styles_xml),
    ]
    for i, (_, body) in enumerate(all_sheets):
        parts.append((f"xl/worksheets/sheet{i + 1}.xml", f'{DECL}<worksheet xmlns="{X}">{body}</worksheet>'))
    return zipped(parts)


with open(os.path.join(out, "formula-workbook.xlsx"), "wb") as f:
    f.write(build_formula_workbook())


def build_excel_workbook(pane='', product=None, num_rows=5000, accounting=False, names=False, shapes=False, slicers=False, comments=False):
    """A sales list the way Excel saves one: every row has spans and x14ac:dyDescent, some a
    height or a style, the text (about 9,000 strings) is in a shared string table with rich and
    phonetic entries, and a shared formula fills a column."""
    main_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
    sheet_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
    sst_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"
    styles_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"
    rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
    mc = "http://schemas.openxmlformats.org/markup-compatibility/2006"
    x14ac = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac"

    strings = []
    index = {}

    def s(text):
        if text not in index:
            index[text] = len(strings)
            strings.append(f"<si><t>{text}</t></si>")
        return index[text]

    def rich(i):
        strings.append(
            '<si><r><rPr><b/><sz val="11"/><color theme="1"/><rFont val="Calibri"/><family val="2"/><scheme val="minor"/></rPr>'
            f'<t>Note {i}:</t></r><r><rPr><sz val="11"/><color theme="1"/><rFont val="Calibri"/><family val="2"/><scheme val="minor"/></rPr>'
            f'<t xml:space="preserve"> follow up</t></r></si>'
        )
        return len(strings) - 1

    def phonetic(i):
        strings.append(f'<si><t>東京{i}</t><rPh sb="0" eb="2"><t>トウキョウ</t></rPh><phoneticPr fontId="1"/></si>')
        return len(strings) - 1

    header = ["Customer", "Region", "Product", "Date", "Units", "Price", "Total", "Notes", "Order"]
    rows = ['<row r="1" spans="1:9" s="1" customFormat="1" ht="20.25" customHeight="1" x14ac:dyDescent="0.3">'
            + "".join(f'<c r="{chr(65 + i)}1" s="1" t="s"><v>{s(h)}</v></c>' for i, h in enumerate(header)) + "</row>"]
    uses = len(header)
    label = ' s="4"' if accounting else ""
    amount = '_(&quot;$&quot;* #,##0.00_);_(&quot;$&quot;* \\(#,##0.00\\);_(&quot;$&quot;* &quot;-&quot;??_);_(@_)' if accounting else '&quot;$&quot;#,##0.00'
    for r in range(2, num_rows + 2):
        cells = [
            f'<c r="A{r}"{label} t="s"><v>{s(f"Customer {r % 4000:04d}")}</v></c>',
            f'<c r="B{r}" t="s"><v>{s(("North", "South", "East", "West")[r % 4])}</v></c>',
            f'<c r="C{r}" t="s"><v>{s(f"Product {r % 40:02d}")}</v></c>',
            f'<c r="D{r}" s="2"><v>{45658 + r % 365}</v></c>',
            f'<c r="E{r}"><v>{1 + r * 7 % 50}</v></c>',
            f'<c r="F{r}" s="3"><v>{(r * 37 % 9000) / 100}</v></c>',
            f'<c r="G{r}" s="3"><f t="shared" ref="G2:G{num_rows + 1}" si="0">E2*F2</f><v>{(1 + r * 7 % 50) * (r * 37 % 9000) / 100}</v></c>'
            if r == 2 else
            f'<c r="G{r}" s="3"><f t="shared" si="0"/><v>{(1 + r * 7 % 50) * (r * 37 % 9000) / 100}</v></c>',
        ]
        uses += 4
        if r % 25 == 0:
            cells.append(f'<c r="H{r}" t="s"><v>{rich(r) if r % 50 else phonetic(r)}</v></c>')
            uses += 1
        cells.append(f'<c r="I{r}" t="s"><v>{s(f"SO-{r:06d}")}</v></c>')
        attrs = ' ht="18" customHeight="1"' if r % 10 == 0 else ""
        if product is not None and r % 40 != product:
            attrs += ' hidden="1"'
        rows.append(f'<row r="{r}" spans="1:9"{attrs} x14ac:dyDescent="0.25">{"".join(cells)}</row>')

    sheet = (
        f'{DECL}<worksheet xmlns="{X}" xmlns:r="{R}" xmlns:mc="{mc}" mc:Ignorable="x14ac" xmlns:x14ac="{x14ac}">'
        f'<dimension ref="A1:I{num_rows + 1}"/><sheetViews><sheetView tabSelected="1" workbookViewId="0">{pane}</sheetView></sheetViews>'
        '<sheetFormatPr defaultRowHeight="15" x14ac:dyDescent="0.25"/><cols><col min="1" max="1" width="18" customWidth="1"/></cols>'
        f'<sheetData>{"".join(rows)}</sheetData>'
        + ("" if product is None else f'<autoFilter ref="A1:I{num_rows + 1}"><filterColumn colId="2"><filters><filter val="Product {product:02d}"/></filters></filterColumn></autoFilter>')
        + '<pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>'
    )
    extra = []
    if shapes:
        # Beside the list: text boxes and check boxes, and cells merged two by two.
        merges = "".join(f'<mergeCell ref="J{r}:K{r}"/>' for r in range(2, num_rows + 2, 5))
        sheet = sheet.replace('<pageMargins', f'<mergeCells count="{len(range(2, num_rows + 2, 5))}">{merges}</mergeCells><pageMargins')
        sheet = sheet.replace('</worksheet>', '<drawing r:id="rId1"/><legacyDrawing r:id="rId2"/></worksheet>')
        extra = shapes_parts()
    if slicers:
        sheet = sheet.replace('</worksheet>', '<drawing r:id="rId1"/><tableParts count="1"><tablePart r:id="rId2"/></tableParts></worksheet>')
        extra = slicers_parts(header, num_rows)
    if comments:
        # And a link on every tenth order.
        links = "".join(f'<hyperlink ref="I{i * 10 + 3}" r:id="rId{i + 10}"/>' for i in range(500))
        sheet = sheet.replace('<pageMargins', f'<hyperlinks>{links}</hyperlinks><pageMargins')
        sheet = sheet.replace('</worksheet>', '<legacyDrawing r:id="rId1"/></worksheet>')
        extra = comments_parts()
    sst = f'{DECL}<sst xmlns="{X}" count="{uses}" uniqueCount="{len(strings)}">{"".join(strings)}</sst>'
    styles = (
        f'{DECL}<styleSheet xmlns="{X}" xmlns:mc="{mc}" mc:Ignorable="x14ac" xmlns:x14ac="{x14ac}">'
        f'<numFmts count="2"><numFmt numFmtId="164" formatCode="{amount}"/><numFmt numFmtId="165" formatCode="@*."/></numFmts>'
        '<fonts count="2" x14ac:knownFonts="1"><font><sz val="11"/><color theme="1"/><name val="Calibri"/><family val="2"/><scheme val="minor"/></font>'
        '<font><b/><sz val="11"/><color theme="1"/><name val="Calibri"/><family val="2"/><scheme val="minor"/></font></fonts>'
        '<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>'
        '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>'
        '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
        '<cellXfs count="5"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>'
        '<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>'
        '<xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>'
        '<xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>'
        '<xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs>'
        '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>'
    )
    defined = "" if not names else "<definedNames>" + "".join(
        f'<definedName name="{h}">Sales!${chr(65 + i)}$2:${chr(65 + i)}${num_rows + 1}</definedName>' for i, h in enumerate(header)
    ) + "</definedNames>"
    return zipped([
        ("[Content_Types].xml", types([
            ("/xl/workbook.xml", main_ct), ("/xl/worksheets/sheet1.xml", sheet_ct),
            ("/xl/sharedStrings.xml", sst_ct), ("/xl/styles.xml", styles_ct),
            *([("/xl/drawings/drawing1.xml", "application/vnd.openxmlformats-officedocument.drawing+xml"),
               ("/xl/drawings/vmlDrawing1.vml", "application/vnd.openxmlformats-officedocument.vmlDrawing")] if shapes else []),
            *([("/xl/drawings/drawing1.xml", "application/vnd.openxmlformats-officedocument.drawing+xml"),
               ("/xl/tables/table1.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"),
               ("/xl/slicers/slicer1.xml", "application/vnd.ms-excel.slicer+xml"),
               *((f"/xl/slicerCaches/slicerCache{i}.xml", "application/vnd.ms-excel.slicerCache+xml") for i in (1, 2)),
               ("/xl/pivotCache/pivotCacheDefinition1.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml"),
               ] if slicers else []),
            *([("/xl/drawings/vmlDrawing1.vml", "application/vnd.openxmlformats-officedocument.vmlDrawing"),
               ("/xl/comments1.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml"),
               ("/xl/threadedComments/threadedComment1.xml", "application/vnd.ms-excel.threadedcomments+xml"),
               ("/xl/persons/person.xml", "application/vnd.ms-excel.person+xml")] if comments else []),
        ])),
        ("_rels/.rels", rels([("rId1", OD, "xl/workbook.xml")])),
        ("xl/workbook.xml", f'{DECL}<workbook xmlns="{X}" xmlns:r="{R}"><sheets><sheet name="Sales" sheetId="1" r:id="rId1"/></sheets>{defined}</workbook>'),
        ("xl/_rels/workbook.xml.rels", rels([
            ("rId1", rel + "worksheet", "worksheets/sheet1.xml"),
            ("rId2", rel + "sharedStrings", "sharedStrings.xml"),
            ("rId3", rel + "styles", "styles.xml"),
            *([("rId4", "http://schemas.microsoft.com/office/2007/relationships/slicerCache", "slicerCaches/slicerCache1.xml"),
               ("rId5", "http://schemas.microsoft.com/office/2007/relationships/slicerCache", "slicerCaches/slicerCache2.xml"),
               ("rId6", rel + "pivotCacheDefinition", "pivotCache/pivotCacheDefinition1.xml")] if slicers else []),
            *([("rId4", "http://schemas.microsoft.com/office/2017/10/relationships/person", "persons/person.xml")] if comments else []),
        ])),
        ("xl/worksheets/sheet1.xml", sheet),
        ("xl/sharedStrings.xml", sst),
        ("xl/styles.xml", styles),
        *extra,
    ])


def shapes_parts():
    """A drawing with 12 text boxes and a legacy one with 12 check boxes, all in the first rows."""
    xdr = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
    a = "http://schemas.openxmlformats.org/drawingml/2006/main"
    rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"

    def corner(tag, col, row):
        return f'<xdr:{tag}><xdr:col>{col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:{tag}>'

    boxes = "".join(
        f'<xdr:twoCellAnchor>{corner("from", 11, i * 3)}{corner("to", 15, i * 3 + 2)}<xdr:sp macro="" textlink="">'
        f'<xdr:nvSpPr><xdr:cNvPr id="{i + 2}" name="TextBox {i + 1}"/><xdr:cNvSpPr txBox="1"/></xdr:nvSpPr>'
        '<xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
        '<a:solidFill><a:srgbClr val="FFF2CC"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="BF9000"/></a:solidFill></a:ln></xdr:spPr>'
        f'<xdr:txBody><a:bodyPr wrap="square"/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1100" b="1"/><a:t>Region {i + 1}:</a:t></a:r>'
        '<a:r><a:rPr lang="en-US" sz="1100"/><a:t> totals are checked at the end of each month.</a:t></a:r></a:p></xdr:txBody></xdr:sp>'
        '<xdr:clientData/></xdr:twoCellAnchor>'
        for i in range(12)
    )
    controls = "".join(
        f'<v:shape id="c{i}" o:spid="_x0000_s{1025 + i}" type="#_x0000_t201" style="position:absolute" filled="f">'
        f'<v:textbox><div style="text-align:left"><font face="Tahoma" size="160" color="auto">Checked {i + 1}</font></div></v:textbox>'
        f'<x:ClientData ObjectType="Checkbox"><x:Anchor>16, 0, {i * 3}, 0, 18, 0, {i * 3 + 1}, 0</x:Anchor><x:Checked>{i % 2}</x:Checked></x:ClientData></v:shape>'
        for i in range(12)
    )
    return [
        ("xl/drawings/drawing1.xml", f'{DECL}<xdr:wsDr xmlns:xdr="{xdr}" xmlns:a="{a}">{boxes}</xdr:wsDr>'),
        ("xl/drawings/vmlDrawing1.vml", '<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" '
         f'xmlns:x="urn:schemas-microsoft-com:office:excel">{controls}</xml>'),
        ("xl/worksheets/_rels/sheet1.xml.rels", rels([
            ("rId1", rel + "drawing", "../drawings/drawing1.xml"),
            ("rId2", rel + "vmlDrawing", "../drawings/vmlDrawing1.vml"),
        ])),
    ]


def comments_parts():
    """300 notes and 100 comments with a reply, on every tenth row, as Excel saves them."""
    tc = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments"
    ms = "http://schemas.microsoft.com/office/2017/10/relationships/"
    rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
    person = "{97249AF3-29DC-004D-97DD-C4B015019060}"
    notes, threads, boxes, authors = [], [], [], ["<author>Ana Lee</author>"]
    look = '<sz val="9"/><color indexed="81"/><rFont val="Tahoma"/><family val="2"/>'
    for i in range(400):
        row, col = i * 10 + 2, 8 if i % 4 else 5
        cell = f"{'ABCDEFGHI'[col]}{row}"
        uid = f"{{{i:08X}-9CE5-524A-8B08-C4942360C466}}"
        if i % 4:
            text = (f'<r><rPr><b/>{look}</rPr><t>Ana Lee:</t></r><r><rPr>{look}</rPr>'
                    f'<t xml:space="preserve">\nOrder {i} was checked against the invoice.</t></r>')
            notes.append(f'<comment ref="{cell}" authorId="0" shapeId="0"><text>{text}</text></comment>')
        else:
            authors.append(f"<author>tc={uid}</author>")
            notes.append(f'<comment ref="{cell}" authorId="{len(authors) - 1}" shapeId="0"><text><t>[Threaded comment]</t></text></comment>')
            for n, said in enumerate(("Is this price still right?", "Yes, until March.")):
                own = f"{{{i:08X}-9CE5-524A-8B08-C4942360C467}}" if n else uid
                parent = f' parentId="{uid}"' if n else ""
                threads.append(f'<threadedComment ref="{cell}" dT="2026-01-05T10:5{n}:58.70" personId="{person}" id="{own}"{parent}><text>{said}</text></threadedComment>')
        boxes.append(
            f'<v:shape id="_x0000_s{1025 + i}" type="#_x0000_t202" style="position:absolute;margin-left:59pt;margin-top:1pt;width:108pt;height:59pt;visibility:hidden" '
            'fillcolor="#ffffe1" o:insetmode="auto"><v:fill color2="#ffffe1"/><v:shadow color="black" obscured="t"/><v:path o:connecttype="none"/>'
            '<v:textbox style="mso-direction-alt:auto"><div style="text-align:left"></div></v:textbox><x:ClientData ObjectType="Note"><x:MoveWithCells/><x:SizeWithCells/>'
            f'<x:Anchor>{col + 1}, 15, {row - 2}, 10, {col + 3}, 15, {row + 2}, 9</x:Anchor><x:AutoFill>False</x:AutoFill><x:Row>{row - 1}</x:Row><x:Column>{col}</x:Column></x:ClientData></v:shape>'
        )
    return [
        ("xl/comments1.xml", f'{DECL}<comments xmlns="{X}"><authors>{"".join(authors)}</authors><commentList>{"".join(notes)}</commentList></comments>'),
        ("xl/threadedComments/threadedComment1.xml", f'{DECL}<ThreadedComments xmlns="{tc}">{"".join(threads)}</ThreadedComments>'),
        ("xl/persons/person.xml", f'{DECL}<personList xmlns="{tc}"><person displayName="Ana Lee" id="{person}" userId="Ana Lee" providerId="None"/></personList>'),
        ("xl/drawings/vmlDrawing1.vml", '<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" '
         f'xmlns:x="urn:schemas-microsoft-com:office:excel">{"".join(boxes)}</xml>'),
        ("xl/worksheets/_rels/sheet1.xml.rels", rels([
            ("rId1", rel + "vmlDrawing", "../drawings/vmlDrawing1.vml"),
            ("rId2", rel + "comments", "../comments1.xml"),
            ("rId3", ms + "threadedComment", "../threadedComments/threadedComment1.xml"),
        ]).replace("</Relationships>", "".join(
            f'<Relationship Id="rId{i + 10}" Type="{rel}hyperlink" Target="https://example.com/orders/{i}" TargetMode="External"/>' for i in range(500)
        ) + "</Relationships>")),
    ]


def slicers_parts(header, num_rows):
    """The list as a table with a slicer for its products, and one for the customers in a pivot table's cache."""
    xdr = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
    a = "http://schemas.openxmlformats.org/drawingml/2006/main"
    mc = "http://schemas.openxmlformats.org/markup-compatibility/2006"
    sle = "http://schemas.microsoft.com/office/drawing/2010/slicer"
    x14 = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"
    x15 = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main"
    rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"

    def corner(tag, col, row):
        return f'<xdr:{tag}><xdr:col>{col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:{tag}>'

    frames = "".join(
        f'<xdr:twoCellAnchor editAs="oneCell">{corner("from", col, 1)}{corner("to", col + 3, 14)}<mc:AlternateContent xmlns:mc="{mc}">'
        f'<mc:Choice xmlns:sle15="http://schemas.microsoft.com/office/drawing/2012/slicer" Requires="sle15"><xdr:graphicFrame macro="">'
        f'<xdr:nvGraphicFramePr><xdr:cNvPr id="{col}" name="{name}"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>'
        f'<xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="{sle}"><sle:slicer xmlns:sle="{sle}" name="{name}"/>'
        '</a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice><mc:Fallback/></mc:AlternateContent><xdr:clientData/></xdr:twoCellAnchor>'
        for name, col in (("Product", 11), ("Customer", 15))
    )
    customers = [f"Customer {i:04d}" for i in range(2000)]
    columns = "".join(f'<tableColumn id="{i + 1}" name="{h}"/>' for i, h in enumerate(header))
    return [
        ("xl/drawings/drawing1.xml", f'{DECL}<xdr:wsDr xmlns:xdr="{xdr}" xmlns:a="{a}">{frames}</xdr:wsDr>'),
        ("xl/worksheets/_rels/sheet1.xml.rels", rels([
            ("rId1", rel + "drawing", "../drawings/drawing1.xml"),
            ("rId2", rel + "table", "../tables/table1.xml"),
            ("rId3", "http://schemas.microsoft.com/office/2007/relationships/slicer", "../slicers/slicer1.xml"),
        ])),
        ("xl/tables/table1.xml", f'{DECL}<table xmlns="{X}" id="1" name="Sales" displayName="Sales" ref="A1:I{num_rows + 1}" totalsRowShown="0">'
         f'<autoFilter ref="A1:I{num_rows + 1}"/><tableColumns count="{len(header)}">{columns}</tableColumns></table>'),
        ("xl/slicers/slicer1.xml", f'{DECL}<slicers xmlns="{x14}">' + "".join(
            f'<slicer name="{name}" cache="Slicer_{name}" caption="{name}" rowHeight="241300"/>' for name in ("Product", "Customer")) + '</slicers>'),
        ("xl/slicerCaches/slicerCache1.xml", f'{DECL}<slicerCacheDefinition xmlns="{x14}" xmlns:x="{X}" name="Slicer_Product" sourceName="Product"><extLst>'
         f'<x:ext uri="{{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}}" xmlns:x15="{x15}"><x15:tableSlicerCache tableId="1" column="3"/></x:ext></extLst></slicerCacheDefinition>'),
        ("xl/slicerCaches/slicerCache2.xml", f'{DECL}<slicerCacheDefinition xmlns="{x14}" name="Slicer_Customer" sourceName="Customer"><data><tabular pivotCacheId="7">'
         f'<items count="{len(customers)}">' + "".join(f'<i x="{i}" s="1"/>' for i in range(len(customers))) + '</items></tabular></data></slicerCacheDefinition>'),
        ("xl/pivotCache/pivotCacheDefinition1.xml", f'{DECL}<pivotCacheDefinition xmlns="{X}"><cacheFields count="1"><cacheField name="Customer" numFmtId="0">'
         f'<sharedItems count="{len(customers)}">' + "".join(f'<s v="{c}"/>' for c in customers) + '</sharedItems></cacheField></cacheFields>'
         f'<extLst><ext uri="{{725AE2AE-9491-48be-B2B4-4EB974FC3084}}" xmlns:x14="{x14}"><x14:pivotCacheDefinition pivotCacheId="7"/></ext></extLst></pivotCacheDefinition>'),
    ]


with open(os.path.join(out, "excel-sheet.xlsx"), "wb") as f:
    f.write(build_excel_workbook())
# The same with its header row and first column frozen.
with open(os.path.join(out, "frozen-sheet.xlsx"), "wb") as f:
    f.write(build_excel_workbook(
        '<pane xSplit="1" ySplit="1" topLeftCell="B2" activePane="bottomRight" state="frozen"/>'
        '<selection pane="topRight"/><selection pane="bottomLeft"/><selection pane="bottomRight"/>'
    ))
# The same filtered to one product, so 39 of every 40 rows are hidden.
with open(os.path.join(out, "filtered-sheet.xlsx"), "wb") as f:
    f.write(build_excel_workbook(product=7))
# The same with formats that fill their cells: amounts in Excel's accounting format, and dots after names.
with open(os.path.join(out, "accounting-sheet.xlsx"), "wb") as f:
    f.write(build_excel_workbook(accounting=True))
# The same with text boxes, check boxes and merged cells beside the list.
with open(os.path.join(out, "shapes-sheet.xlsx"), "wb") as f:
    f.write(build_excel_workbook(shapes=True))
# The same as a table, with slicers beside it.
with open(os.path.join(out, "comments-sheet.xlsx"), "wb") as f:
    f.write(build_excel_workbook(comments=True))
with open(os.path.join(out, "slicers-sheet.xlsx"), "wb") as f:
    f.write(build_excel_workbook(slicers=True))
# Filtered to one product, with a name for each column: its 100 shown rows are 100 separate runs.
with open(os.path.join(out, "shared-list.xlsx"), "wb") as f:
    f.write(build_excel_workbook(product=7, num_rows=4000, names=True))


# ---------------------------------------------------------------------------
# 3b. Financial model: defined names, whole-column SUMIFS, and whole-row SUMIFS
#     that include their own cell (as the PBO budget model has them)
# ---------------------------------------------------------------------------
def build_model_workbook():
    main_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
    sheet_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
    ws_rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"
    regions = ("North", "South", "East", "West")
    months = 24
    data_rows = 3000
    forecast_rows = 400
    growth, rate = 0.02, 1.1

    def col(c):
        s = ""
        c += 1
        while c:
            c, rem = divmod(c - 1, 26)
            s = chr(65 + rem) + s
        return s

    def text(ref, t):
        return f'<c r="{ref}" t="inlineStr"><is><t>{t}</t></is></c>'

    inputs = (
        f'<sheetData><row r="1">{text("A1", "Growth")}<c r="B1"><v>{growth}</v></c></row>'
        f'<row r="2">{text("A2", "Rate")}<c r="B2"><v>{rate}</v></c></row>'
        f'<row r="4">{text("A4", "Note")}{text("B4", "draft")}</row></sheetData>'
    )

    totals = {}
    data = ['<row r="1">' + text("A1", "Region") + text("B1", "Month") + text("C1", "Amount") + "</row>"]
    for i in range(data_rows):
        r = i + 2
        reg = regions[i % 4]
        month = (i * 7) % months + 1
        amount = round(100 + (i * 37) % 900 + (i % 13) * 0.25, 2)
        totals[(reg, month)] = totals.get((reg, month), 0.0) + amount
        data.append(f'<row r="{r}">{text(f"A{r}", reg)}<c r="B{r}"><v>{month}</v></c><c r="C{r}"><v>{amount}</v></c></row>')

    # Calc: month totals by region (whole-column SUMIFS), then a column per year adding up its
    # months with a whole-row SUMIFS that includes its own cell. Row 20 holds each month's year.
    year_cols = (months, months + 1)
    calc = ['<row r="1">' + "".join(f'<c r="{col(m)}1"><v>{m}</v></c>' for m in range(1, months + 1))
            + f'<c r="{col(year_cols[0] + 1)}1"><v>1</v></c><c r="{col(year_cols[1] + 1)}1"><f>{col(year_cols[0] + 1)}1+1</f><v>2</v></c></row>']
    for k, reg in enumerate(regions):
        r = k + 2
        cells = [text(f"A{r}", reg)]
        for m in range(1, months + 1):
            v = totals.get((reg, m), 0.0)
            cells.append(f'<c r="{col(m)}{r}"><f>SUMIFS(Data!$C:$C,Data!$A:$A,$A{r},Data!$B:$B,{col(m)}$1)</f><v>{v:.4f}</v></c>')
        for y, c in enumerate(year_cols):
            v = sum(totals.get((reg, m), 0.0) for m in range(1, months + 1) if (m - 1) // 12 == y)
            cells.append(f'<c r="{col(c + 1)}{r}"><f>SUMIFS({r}:{r},$20:$20,{col(c + 1)}$1)</f><v>{v:.4f}</v></c>')
        calc.append(f'<row r="{r}">{"".join(cells)}</row>')
    calc.append('<row r="20">' + "".join(f'<c r="{col(m)}20"><v>{(m - 1) // 12 + 1}</v></c>' for m in range(1, months + 1)) + "</row>")

    # Forecast: every cell uses the names Growth and Rate.
    forecast = ['<row r="1">' + "".join(f'<c r="{col(m)}1"><v>{m}</v></c>' for m in range(1, months + 1)) + "</row>"]
    for i in range(forecast_rows):
        r = i + 2
        reg_row = i % 4 + 2
        cells = [f'<c r="A{r}"><v>{i + 1}</v></c>']
        for m in range(1, months + 1):
            base = totals.get((regions[i % 4], m), 0.0)
            v = base * (1 + growth) ** m * rate * ((i + 1) / forecast_rows)
            cells.append(f'<c r="{col(m)}{r}"><f>Calc!{col(m)}${reg_row}*(1+Growth)^{col(m)}$1*Rate*($A{r}/{forecast_rows})</f><v>{v:.6f}</v></c>')
        forecast.append(f'<row r="{r}">{"".join(cells)}</row>')

    all_sheets = [
        ("Inputs", inputs),
        ("Data", f'<sheetData>{"".join(data)}</sheetData>'),
        ("Calc", f'<sheetData>{"".join(calc)}</sheetData>'),
        ("Forecast", f'<sheetData>{"".join(forecast)}</sheetData>'),
    ]
    sheet_entries = "".join(f'<sheet name="{name}" sheetId="{i + 1}" r:id="rId{i + 1}"/>' for i, (name, _) in enumerate(all_sheets))
    names = '<definedNames><definedName name="Growth">Inputs!$B$1</definedName><definedName name="Rate">Inputs!$B$2</definedName></definedNames>'
    wb_rels = [(f"rId{i + 1}", ws_rel, f"worksheets/sheet{i + 1}.xml") for i in range(len(all_sheets))]
    overrides = [("/xl/workbook.xml", main_ct)] + [(f"/xl/worksheets/sheet{i + 1}.xml", sheet_ct) for i in range(len(all_sheets))]
    parts = [
        ("[Content_Types].xml", types(overrides)),
        ("_rels/.rels", rels([("rId1", OD, "xl/workbook.xml")])),
        ("xl/workbook.xml", f'{DECL}<workbook xmlns="{X}" xmlns:r="{R}"><sheets>{sheet_entries}</sheets>{names}</workbook>'),
        ("xl/_rels/workbook.xml.rels", rels(wb_rels)),
    ]
    for i, (_, body) in enumerate(all_sheets):
        parts.append((f"xl/worksheets/sheet{i + 1}.xml", f'{DECL}<worksheet xmlns="{X}">{body}</worksheet>'))
    return zipped(parts)


with open(os.path.join(out, "model-workbook.xlsx"), "wb") as f:
    f.write(build_model_workbook())


# ---------------------------------------------------------------------------
# 3c. 120,000 formulas with the markup real files have: LibreOffice's `aca="false"` on every
#     formula, and Excel's `ca="1"` on shared formulas that depend on a volatile one
# ---------------------------------------------------------------------------
def build_formula_markup_workbook(num_rows=12000, cols=5):
    main_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
    sheet_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
    ws_rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"
    letters = "BCDEFGH"[:cols]
    ledger, model = [], []
    for r in range(1, num_rows + 1):
        cells = "".join(f'<c r="{c}{r}"><f aca="false">A{r}*{i + 2}</f><v>{r * (i + 2)}</v></c>' for i, c in enumerate(letters))
        ledger.append(f'<row r="{r}"><c r="A{r}"><v>{r}</v></c>{cells}</row>')
        cells = "".join(
            f'<c r="{c}{r}"><f t="shared" ref="{c}1:{c}{num_rows}" ca="1" si="{i}">Ledger!{c}1+$A$1</f><v>{r * (i + 2) + 1}</v></c>'
            if r == 1 else
            f'<c r="{c}{r}"><f t="shared" ca="1" si="{i}"/><v>{r * (i + 2) + 1}</v></c>'
            for i, c in enumerate(letters)
        )
        first = '<c r="A1"><v>1</v></c>' if r == 1 else ""
        model.append(f'<row r="{r}">{first}{cells}</row>')
    sheet = lambda rows: f'{DECL}<worksheet xmlns="{X}"><sheetData>{"".join(rows)}</sheetData></worksheet>'
    return zipped([
        ("[Content_Types].xml", types([("/xl/workbook.xml", main_ct), ("/xl/worksheets/sheet1.xml", sheet_ct), ("/xl/worksheets/sheet2.xml", sheet_ct)])),
        ("_rels/.rels", rels([("rId1", OD, "xl/workbook.xml")])),
        ("xl/workbook.xml", f'{DECL}<workbook xmlns="{X}" xmlns:r="{R}"><sheets><sheet name="Ledger" sheetId="1" r:id="rId1"/><sheet name="Model" sheetId="2" r:id="rId2"/></sheets></workbook>'),
        ("xl/_rels/workbook.xml.rels", rels([("rId1", ws_rel, "worksheets/sheet1.xml"), ("rId2", ws_rel, "worksheets/sheet2.xml")])),
        ("xl/worksheets/sheet1.xml", sheet(ledger)),
        ("xl/worksheets/sheet2.xml", sheet(model)),
    ])


with open(os.path.join(out, "formula-markup.xlsx"), "wb") as f:
    f.write(build_formula_markup_workbook())


# ---------------------------------------------------------------------------
# 4. Heavy PowerPoint deck (120 slides, theme/master/layout, shapes, styled
#    text, tables, embedded PNG images, speaker notes)
# ---------------------------------------------------------------------------
def build_large_deck(num_slides=120, charts=False, labels=False, styled=False):
    """`styled` is the look many company templates have: gradients, in text too, soft shadows, cropped
    pictures, one of them gray, hatched cells and arrows."""
    R_NOTES = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide"

    num_images = 8
    palette = ("1F4E79", "2E75B6", "C55A11", "548235", "7030A0", "BF9000")

    theme_xml = (
        f'{DECL}<a:theme xmlns:a="{A}" name="Office Theme">'
        '<a:themeElements>'
        '<a:clrScheme name="Office">'
        '<a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>'
        '<a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2>'
        '<a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2>'
        '<a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4>'
        '<a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6>'
        '<a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink>'
        '</a:clrScheme>'
        '<a:fontScheme name="Office">'
        '<a:majorFont><a:latin typeface="Calibri Light"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont>'
        '<a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont>'
        '</a:fontScheme>'
        '<a:fmtScheme name="Office"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst>'
        '<a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst>'
        '<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>'
        '<a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>'
        '</a:fmtScheme>'
        '</a:themeElements></a:theme>'
    )

    master_xml = (
        f'{DECL}<p:sldMaster xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}">'
        '<p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val="F8FAFC"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>'
        '<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>'
        '<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>'
        '<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>'
        '</p:sldMaster>'
    )

    if styled:
        master_xml = master_xml.replace(
            '<a:solidFill><a:srgbClr val="F8FAFC"/></a:solidFill>',
            '<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FFFFFF"/></a:gs><a:gs pos="100000"><a:srgbClr val="DBE7F3"/></a:gs></a:gsLst>'
            '<a:path path="circle"><a:fillToRect l="50000" t="50000" r="50000" b="50000"/></a:path></a:gradFill>',
        )

    layout_xml = (
        f'{DECL}<p:sldLayout xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}" type="blank">'
        '<p:cSld name="Blank"><p:spTree>'
        '<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>'
        '</p:spTree></p:cSld></p:sldLayout>'
    )

    overrides = [
        ("/ppt/presentation.xml", PRES_CT),
        ("/ppt/slideMasters/slideMaster1.xml", MASTER_CT),
        ("/ppt/slideLayouts/slideLayout1.xml", LAYOUT_CT),
        ("/ppt/theme/theme1.xml", THEME_CT),
    ]
    pres_rels = [("rIdM1", R_MASTER, "slideMasters/slideMaster1.xml")]
    sld_ids = []
    parts = [
        ("_rels/.rels", rels([("rId1", OD, "ppt/presentation.xml")])),
        ("ppt/theme/theme1.xml", theme_xml),
        ("ppt/slideMasters/slideMaster1.xml", master_xml),
        ("ppt/slideMasters/_rels/slideMaster1.xml.rels", rels([("rId1", R_LAYOUT, "../slideLayouts/slideLayout1.xml"), ("rId2", R_THEME, "../theme/theme1.xml")])),
        ("ppt/slideLayouts/slideLayout1.xml", layout_xml),
        ("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels([("rId1", R_MASTER, "../slideMasters/slideMaster1.xml")])),
    ]

    for img_i in range(1, num_images + 1):
        parts.append((f"ppt/media/image{img_i}.png", make_png(240, 150, img_i)))

    def shape_box(sid, name, x, y, cx, cy, fill_hex, text_paras, geom="roundRect"):
        paras_xml = "".join(text_paras)
        fill = f'<a:solidFill><a:srgbClr val="{fill_hex}"/></a:solidFill>'
        effects = ""
        if styled:
            fill = (
                f'<a:gradFill rotWithShape="1"><a:gsLst><a:gs pos="0"><a:srgbClr val="{fill_hex}"/></a:gs><a:gs pos="100000"><a:srgbClr val="{fill_hex}">'
                '<a:lumMod val="85000"/></a:srgbClr></a:gs></a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill>'
            )
            effects = (
                '<a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000" algn="tl" rotWithShape="0">'
                '<a:prstClr val="black"><a:alpha val="40000"/></a:prstClr></a:outerShdw></a:effectLst>'
            )
        return (
            f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>'
            f'<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>'
            f'<a:prstGeom prst="{geom}"><a:avLst/></a:prstGeom>'
            f'{fill}'
            f'<a:ln w="12700"><a:solidFill><a:srgbClr val="CBD5E1"/></a:solidFill></a:ln>{effects}</p:spPr>'
            f'<p:txBody><a:bodyPr wrap="square" lIns="91440" tIns="45720" rIns="91440" bIns="45720"/><a:lstStyle/>{paras_xml}</p:txBody></p:sp>'
        )

    def slide_table(sid, x, y, cx, cy, slide_n):
        cols = 5
        rows_n = 4
        col_w = cx // cols
        row_h = cy // rows_n
        grid = "".join(f'<a:gridCol w="{col_w}"/>' for _ in range(cols))
        trs = []
        for r in range(rows_n):
            tcs = []
            for c in range(cols):
                val = f"Q{c + 1} Metric" if r == 0 else f"{(slide_n * 13 + r * 7 + c * 3) % 997}"
                bg = "1F4E79" if r == 0 else ("FFFFFF" if r % 2 == 1 else "F1F5F9")
                fg = "FFFFFF" if r == 0 else "1E293B"
                tcs.append(
                    f'<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>'
                    f'<a:p><a:r><a:rPr lang="en-US" sz="1200" b="{"1" if r == 0 else "0"}"><a:solidFill><a:srgbClr val="{fg}"/></a:solidFill></a:rPr><a:t>{val}</a:t></a:r></a:p>'
                    f'</a:txBody><a:tcPr><a:solidFill><a:srgbClr val="{bg}"/></a:solidFill></a:tcPr></a:tc>'
                )
            trs.append(f'<a:tr h="{row_h}">{"".join(tcs)}</a:tr>')
        return (
            f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{sid}" name="Table {sid}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
            f'<p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></p:xfrm>'
            f'<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">'
            f'<a:tbl><a:tblPr firstRow="1" bandRow="1"/><a:tblGrid>{grid}</a:tblGrid>{"".join(trs)}</a:tbl>'
            f'</a:graphicData></a:graphic></p:graphicFrame>'
        )

    for s in range(1, num_slides + 1):
        accent = palette[s % len(palette)]
        s_rels = [("rId1", R_LAYOUT, "../slideLayouts/slideLayout1.xml")]
        shapes = []

        # Title banner
        shapes.append(
            shape_box(
                2,
                "Title",
                457200,
                274320,
                11277600,
                822960,
                accent,
                [
                    f'<a:p><a:r><a:rPr lang="en-US" sz="2800" b="1"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:rPr>'
                    f'<a:t>Slide {s:03d}: Regional Performance &amp; Operational Review</a:t></a:r></a:p>'
                ],
                geom="rect",
            )
        )

        # Two rich multi-paragraph text cards
        for card in range(2):
            bullets = []
            for b in range(5):
                bullets.append(
                    f'<a:p><a:pPr marL="228600" indent="-171450"><a:buChar char="•"/></a:pPr>'
                    f'<a:r><a:rPr lang="en-US" sz="1400" b="1"><a:solidFill><a:srgbClr val="{accent}"/></a:solidFill></a:rPr><a:t>Key {s}.{card}.{b}: </a:t></a:r>'
                    f'<a:r><a:rPr lang="en-US" sz="1400"><a:solidFill><a:srgbClr val="334155"/></a:solidFill></a:rPr>'
                    f'<a:t>Quarterly operational throughput rose {(s * 7 + b * 3) % 42}% across distributed teams.</a:t></a:r></a:p>'
                )
            shapes.append(
                shape_box(
                    10 + card,
                    f"Card {card}",
                    457200 + card * 5715000,
                    1280160,
                    5562600,
                    2438400,
                    "FFFFFF",
                    bullets,
                )
            )

        # Decorative KPI badges
        for k in range(3):
            shapes.append(
                shape_box(
                    20 + k,
                    f"KPI {k}",
                    457200 + k * 1905000,
                    3886200,
                    1752600,
                    762000,
                    "E2E8F0",
                    [
                        f'<a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="en-US" sz="1800" b="1"><a:solidFill><a:srgbClr val="{accent}"/></a:solidFill></a:rPr>'
                        f'<a:t>${(s * 11 + k * 29) % 950}K</a:t></a:r></a:p>'
                    ],
                    geom="ellipse" if k == 2 else "roundRect",
                )
            )

        # Every 2nd slide gets an embedded PNG picture
        if s % 2 == 0:
            img_idx = ((s // 2) % num_images) + 1
            s_rels.append(("rIdImg", R_IMAGE, f"../media/image{img_idx}.png"))
            shapes.append(
                '<p:pic>'
                '<p:nvPicPr><p:cNvPr id="30" name="Chart Image"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>'
                '<p:blipFill><a:blip r:embed="rIdImg"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>'
                '<p:spPr><a:xfrm><a:off x="6172200" y="3886200"/><a:ext cx="5562600" cy="2590800"/></a:xfrm>'
                '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>'
            )

        if styled:
            shapes[-1] = shapes[-1].replace('<a:ext cx="5562600" cy="2590800"/></a:xfrm><a:prstGeom prst="rect">', '<a:ext cx="5562600" cy="2590800"/></a:xfrm><a:prstGeom prst="roundRect">')
            shapes.append(
                '<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="35" name="Arrow"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr>'
                '<p:spPr><a:xfrm><a:off x="2209800" y="4267200"/><a:ext cx="152400" cy="0"/></a:xfrm><a:prstGeom prst="straightConnector1"><a:avLst/></a:prstGeom>'
                f'<a:ln w="19050"><a:solidFill><a:srgbClr val="{accent}"/></a:solidFill><a:tailEnd type="triangle"/></a:ln></p:spPr></p:cxnSp>'
            )

        # Every 3rd slide gets a 4x5 table
        if s % 3 == 0:
            shapes.append(slide_table(40, 457200, 4800600, 5562600, 1752600, s))

        if styled:
            stops = '<a:gs pos="0"><a:srgbClr val="FFFFFF"/></a:gs><a:gs pos="100000"><a:srgbClr val="FDE68A"/></a:gs>'
            hatch = '<a:pattFill prst="wdUpDiag"><a:fgClr><a:srgbClr val="1F4E79"/></a:fgClr><a:bgClr><a:srgbClr val="2E6496"/></a:bgClr></a:pattFill>'
            shapes[0] = shapes[0].replace('b="1"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>', f'b="1"><a:gradFill><a:gsLst>{stops}</a:gsLst><a:lin ang="0"/></a:gradFill>')
            shapes = [x.replace('<a:tcPr><a:solidFill><a:srgbClr val="1F4E79"/></a:solidFill>', f"<a:tcPr>{hatch}") for x in shapes]
            if s == 4:
                shapes = [x.replace('<a:blip r:embed="rIdImg"/>', '<a:blip r:embed="rIdImg"><a:grayscl/></a:blip>') for x in shapes]

        if labels:
            shapes = [
                shape_box(100 + k, f"Label {k}", 250000 + k % 5 * 2300000, 150000 + k // 5 * 650000,
                          2100000, 580000, "FFFFFF", [f"<a:p><a:r><a:t>Budget {k}</a:t></a:r></a:p>"])
                for k in range(50)
            ]

        if charts and s % 5 == 1:
            # Keep the editable title above two years of weekly sales and a SmartArt process.
            shapes = shapes[:1]
            c = "http://schemas.openxmlformats.org/drawingml/2006/chart"
            d = "http://schemas.openxmlformats.org/drawingml/2006/diagram"

            def graphic(sid, x, y, w, h, uri, data):
                return (
                    f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{sid}" name="Graphic {sid}"/>'
                    f'<p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
                    f'<p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></p:xfrm>'
                    f'<a:graphic><a:graphicData uri="{uri}">{data}</a:graphicData></a:graphic></p:graphicFrame>'
                )

            for n in range(2):
                series = []
                for i, name in enumerate(["North", "South", "East", "West"]):
                    points = "".join(
                        f'<c:pt idx="{j}"><c:v>{100 + 40*i + j + (j*(7+n+i)) % 41}</c:v></c:pt>'
                        for j in range(104)
                    )
                    series.append(
                        f'<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:tx><c:v>{name}</c:v></c:tx>'
                        f'<c:val><c:numLit><c:ptCount val="104"/>{points}</c:numLit></c:val></c:ser>'
                    )
                path = f"charts/chart{2*s-1+n}.xml"
                parts.append((f"ppt/{path}", (
                    f'{DECL}<c:chartSpace xmlns:c="{c}"><c:chart><c:plotArea><c:lineChart>'
                    f'{"".join(series)}</c:lineChart></c:plotArea><c:legend/></c:chart></c:chartSpace>'
                )))
                overrides.append((f"/ppt/{path}", "application/vnd.openxmlformats-officedocument.drawingml.chart+xml"))
                s_rels.append((f"chart{n}", f"{R}/chart", f"../{path}"))
                shapes.append(graphic(3+n, 457200+n*5715000, 1280160, 5562600, 3600000, c,
                                      f'<c:chart xmlns:c="{c}" r:id="chart{n}"/>'))

            nodes = ['<d:pt modelId="0" type="doc"/>']
            links = []
            for i, label in enumerate(["Plan", "Source", "Build", "Ship", "Review"], 1):
                nodes.append(f'<d:pt modelId="{i}"><d:prSet loCatId="process"/><d:t><a:p><a:r><a:t>{label}</a:t></a:r></a:p></d:t></d:pt>')
                links.append(f'<d:cxn modelId="{10+i}" srcId="0" destId="{i}" srcOrd="{i}" destOrd="0"/>')
            parts.append((f"ppt/diagrams/data{s}.xml", (
                f'{DECL}<d:dataModel xmlns:d="{d}" xmlns:a="{A}"><d:ptLst>{"".join(nodes)}</d:ptLst>'
                f'<d:cxnLst>{"".join(links)}</d:cxnLst></d:dataModel>'
            )))
            overrides.append((f"/ppt/diagrams/data{s}.xml", "application/vnd.openxmlformats-officedocument.drawingml.diagramData+xml"))
            s_rels.append(("process", f"{R}/diagramData", f"../diagrams/data{s}.xml"))
            shapes.append(graphic(5, 457200, 5100000, 11277600, 1200000, d, f'<d:relIds xmlns:d="{d}" r:dm="process"/>'))

        # Every 4th slide gets speaker notes
        if s % 4 == 0:
            s_rels.append(("rIdNotes", R_NOTES, f"../notesSlides/notesSlide{s}.xml"))
            overrides.append((f"/ppt/notesSlides/notesSlide{s}.xml", NOTES_CT))
            notes_xml = (
                f'{DECL}<p:notes xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}">'
                '<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>'
                '<p:sp><p:nvSpPr><p:cNvPr id="2" name="Notes"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr>'
                '<p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>'
                f'<a:p><a:r><a:t>Presenter notes for slide {s}: walk through regional metrics and next quarter targets.</a:t></a:r></a:p>'
                '</p:txBody></p:sp></p:spTree></p:cSld></p:notes>'
            )
            parts.append((f"ppt/notesSlides/notesSlide{s}.xml", notes_xml))
            parts.append((f"ppt/notesSlides/_rels/notesSlide{s}.xml.rels", rels([("rId1", R_SLIDE, f"../slides/slide{s}.xml")])))

        slide_xml = (
            f'{DECL}<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}">'
            '<p:cSld><p:spTree>'
            '<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>'
            f'{"".join(shapes)}'
            '</p:spTree></p:cSld></p:sld>'
        )
        parts.append((f"ppt/slides/slide{s}.xml", slide_xml))
        parts.append((f"ppt/slides/_rels/slide{s}.xml.rels", rels(s_rels)))
        overrides.append((f"/ppt/slides/slide{s}.xml", SLIDE_CT))
        pres_rels.append((f"rIdS{s}", R_SLIDE, f"slides/slide{s}.xml"))
        sld_ids.append(f'<p:sldId id="{255 + s}" r:id="rIdS{s}"/>')

    pres_xml = (
        f'{DECL}<p:presentation xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}">'
        '<p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rIdM1"/></p:sldMasterIdLst>'
        f'<p:sldIdLst>{"".join(sld_ids)}</p:sldIdLst>'
        '<p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/>'
        '</p:presentation>'
    )
    parts.append(("ppt/presentation.xml", pres_xml))
    parts.append(("ppt/_rels/presentation.xml.rels", rels(pres_rels)))
    ct_defaults = (
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Default Extension="png" ContentType="image/png"/>'
    )
    ct_overrides = "".join(f'<Override PartName="{p}" ContentType="{t}"/>' for p, t in overrides)
    parts.insert(0, ("[Content_Types].xml", f'{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">{ct_defaults}{ct_overrides}</Types>'))
    return zipped(parts)


def slide_history_versions():
    # These versions share one deck. Only slide 84's title changes, beside a picture and table.
    with zipfile.ZipFile(io.BytesIO(build_large_deck(90))) as deck:
        parts = {name: deck.read(name) for name in deck.namelist()}

    # Charts elsewhere in the deck should never be read to inspect slide 84.
    chart = "http://schemas.openxmlformats.org/drawingml/2006/chart"
    frame = (
        '<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="50" name="Sales"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
        '<p:xfrm><a:off x="6172200" y="3886200"/><a:ext cx="5562600" cy="2590800"/></p:xfrm>'
        f'<a:graphic><a:graphicData uri="{chart}"><c:chart xmlns:c="{chart}" r:id="rIdChart"/></a:graphicData></a:graphic></p:graphicFrame>'
    )

    def append_xml(part, closing, xml):
        parts[part] = parts[part].replace(closing, xml.encode() + closing)

    for s in range(5, 90, 10):
        append_xml(f"ppt/slides/slide{s}.xml", b"</p:spTree>", frame)
        append_xml(f"ppt/slides/_rels/slide{s}.xml.rels", b"</Relationships>",
                   f'<Relationship Id="rIdChart" Type="{R}/chart" Target="../charts/chart{s}.xml"/>')
        append_xml("[Content_Types].xml", b"</Types>",
                   f'<Override PartName="/ppt/charts/chart{s}.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>')
        parts[f"ppt/charts/chart{s}.xml"] = (
            f'{DECL}<c:chartSpace xmlns:c="{chart}"><c:chart><c:plotArea><c:pieChart><c:ser>'
            '<c:idx val="0"/><c:order val="0"/><c:val><c:numLit><c:ptCount val="2"/>'
            f'<c:pt idx="0"><c:v>{s}</c:v></c:pt><c:pt idx="1"><c:v>{100 - s}</c:v></c:pt>'
            '</c:numLit></c:val></c:ser></c:pieChart></c:plotArea></c:chart></c:chartSpace>'
        )

    part = "ppt/slides/slide84.xml"
    original = parts[part]
    for version in range(4):
        parts[part] = original.replace(b"Operational Review", f"Operational Review v{version}".encode())
        yield zipped(parts.items())


for version, data in enumerate(slide_history_versions()):
    with open(os.path.join(out, f"slide-history-{version}.pptx"), "wb") as f:
        f.write(data)


with open(os.path.join(out, "large-deck.pptx"), "wb") as f:
    f.write(build_large_deck(120))
with open(os.path.join(out, "normal-deck.pptx"), "wb") as f:
    f.write(build_large_deck(12))
with open(os.path.join(out, "photo-deck.pptx"), "wb") as f:
    # The normal deck with photos as cameras take them, and text boxes that grow with their text.
    with zipfile.ZipFile(io.BytesIO(build_large_deck(12))) as deck:
        parts = {name: deck.read(name) for name in deck.namelist()}
    for name in parts:
        if name.startswith("ppt/media/"):
            parts[name] = make_png(3600, 2400, int(re.search(r"\d+", name)[0]), level=1)
        elif name.startswith("ppt/slides/slide"):
            parts[name] = parts[name].replace(b'bIns="45720"/>', b'bIns="45720"><a:spAutoFit/></a:bodyPr>')
    with zipfile.ZipFile(f, "w", zipfile.ZIP_STORED) as deck:
        for name, data in parts.items():
            deck.writestr(name, data)
with open(os.path.join(out, "styled-deck.pptx"), "wb") as f:
    f.write(build_large_deck(12, styled=True))
with open(os.path.join(out, "replace-deck.pptx"), "wb") as f:
    f.write(build_large_deck(20, labels=True))
with open(os.path.join(out, "chart-slide.pptx"), "wb") as f:
    f.write(build_large_deck(1, charts=True))
with open(os.path.join(out, "mixed-deck.pptx"), "wb") as f:
    f.write(build_large_deck(120, charts=True))


# An old .ppt of a normal size: 30 slides of text, shapes and tables, and a photo-sized picture on each
# third one. The records come from the same code as the samples.
legacy_spec = importlib.util.spec_from_file_location("legacy", os.path.join(os.path.dirname(__file__), "../samples/make-legacy-ppt.py"))
legacy = importlib.util.module_from_spec(legacy_spec)
sys.dont_write_bytecode = True
legacy_spec.loader.exec_module(legacy)


def build_legacy_deck(num_slides=30):
    slides = [(legacy.title_slide(), [(6, "Operational Review"), (5, "Prepared for the board")])]
    for i in range(1, num_slides):
        if i % 3 == 0:
            slides.append((legacy.shapes_slide(1 + i // 3 % 4), [(0, f"Site {i}"), (1, "Sales rose in the north\rCosts fell\rTwo people joined")]))
        elif i % 3 == 1:
            slides.append((legacy.table_slide(7), [(0, f"Results {i}")]))
        else:
            body = "\r".join(f"Point {n} of slide {i}, with enough words in it to run on to a second line" for n in range(1, 6))
            slides.append((legacy.page(0x03EE, legacy.slide_atom(1, [13, 14], legacy.MASTER), [
                legacy.drawn(1025, 1, (288, 173, 5472, 893), legacy.outlined(0), client=legacy.placeholder(0, 13)),
                legacy.drawn(1026, 1, (288, 1008, 5472, 3859), legacy.outlined(1), client=legacy.placeholder(1, 14)),
            ], {}, legacy.scheme(*legacy.COLORS)), [(0, f"Plan {i}"), (1, body)]))
    return legacy.design_deck(slides, [legacy.png(500 + n * 20) for n in range(4)])


with open(os.path.join(out, "normal-deck.ppt"), "wb") as f:
    f.write(build_legacy_deck())


# A report from another app, of a normal size: 30 pages of headings, text, lists and tables, with photos.
def build_rtf(pages=30):
    words = "The harbor plan moves the ferry landing north and keeps the old pier open for walkers through the summer".split()
    parts = [
        r"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\froman\fcharset0 Times New Roman;}{\f1\fswiss\fcharset0 Arial;}}",
        r"{\colortbl;\red31\green78\blue121;}{\stylesheet{\f0\fs22\sa120 Normal;}{\s1\sb240\sa120\keepn\outlinelevel0\f1\fs32\b\cf1 heading 1;}}",
        r"\paperw12240\paperh15840\margl1440\margr1440\margt1440\margb1440 ",
    ]
    for page in range(pages):
        parts.append(rf"\pard\plain\s1\sb240\sa120\keepn\outlinelevel0\f1\fs32\b\cf1 Part {page + 1}\par")
        for n in range(6):
            text = " ".join(words[(n + i * 7) % len(words)] for i in range(70))
            parts.append(rf"\pard\plain\f0\fs22\sa120 {text[:60]}{{\b {text[60:120]}}}{text[120:]}\par")
        for row in range(6):
            parts.append(r"\trowd\trgaph108\cellx3000\cellx6000\cellx9000\pard\plain\intbl\f0\fs22 ")
            parts.append("".join(rf"{word} {row}\cell " for word in ("Site", "Cost", "Owner")) + r"\row")
        if page % 10 == 0:
            parts.append(r"\pard\plain{\pict\pngblip\picwgoal7200\pichgoal4000 " + legacy.png(400 + page).hex() + r"}\par")
    return "\n".join(parts) + "}"


with open(os.path.join(out, "normal-report.rtf"), "w") as f:
    f.write(build_rtf())


def write_pdf(objs):
    body = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, o in enumerate(objs, 1):
        offsets.append(len(body))
        body += f"{i} 0 obj\n".encode("ascii") + o + b"\nendobj\n"
    xref_pos = len(body)
    body += f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode("ascii")
    for off in offsets:
        body += f"{off:010d} 00000 n \n".encode("ascii")
    body += f"trailer\n<< /Size {len(objs) + 1} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode("ascii")
    return bytes(body)


def pdf_pages(objs, page_nums):
    objs[0] = b"<< /Type /Catalog /Pages 2 0 R >>"
    kids = " ".join(f"{n} 0 R" for n in page_nums)
    objs[1] = f"<< /Type /Pages /Kids [{kids}] /Count {len(page_nums)} >>".encode("ascii")
    return write_pdf(objs)


# ---------------------------------------------------------------------------
# 5. Heavy 150-page PDF with outlines, vector tables, compressed streams,
#    repeated searchable keywords, and unique per-page tokens
# ---------------------------------------------------------------------------
def build_large_pdf():
    num_pages = 150
    chapters = 15
    # Object numbering:
    # 1: Catalog
    # 2: Pages
    # 3: Font F1 (Helvetica)
    # 4: Font F2 (Helvetica-Bold)
    # 5: Outlines root
    # 6 .. 6+2*num_pages-1: (Page, Content) pairs
    # Remaining: chapter outline items
    objs = [None, None, None, None, None]
    objs[2] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"
    objs[3] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>"

    page_obj_nums = []
    for p in range(1, num_pages + 1):
        page_num = len(objs) + 1
        content_num = page_num + 1
        page_obj_nums.append(page_num)

        cmds = [
            "0.12 0.31 0.47 rg 36 740 540 28 re f",
            f"1 1 1 rg BT /F2 13 Tf 48 749 Td (Annual Operational Report - Page {p:03d} of {num_pages}) Tj ET",
            "0.1 0.1 0.1 rg",
        ]
        y = 708
        for line in range(18):
            kw = "quarterly revenue forecast" if (p % 5 == 0 and line == 4) else "operational efficiency metric"
            txt = f"Section {(p - 1) // 10 + 1}.{line + 1}: Tracking {kw} for unit {p:03d} with token pdfpage{p:03d}row{line:02d}."
            cmds.append(f"BT /F1 10 Tf 42 {y} Td ({txt}) Tj ET")
            y -= 18

        # Simple 4x6 vector table in the lower half of each page
        top_y = 350
        row_h = 24
        col_x = (42, 170, 300, 430, 560)
        cmds.append("0.75 0.78 0.82 RG 0.5 w")
        for r in range(7):
            ry = top_y - r * row_h
            cmds.append(f"{col_x[0]} {ry} m {col_x[-1]} {ry} l S")
        for cx in col_x:
            cmds.append(f"{cx} {top_y} m {cx} {top_y - 6 * row_h} l S")
        for r in range(6):
            ty = top_y - r * row_h - 16
            font = "/F2" if r == 0 else "/F1"
            vals = ("Region", "Units", "Revenue", "Variance") if r == 0 else (
                f"Zone-{r}",
                str((p * 19 + r * 7) % 900 + 100),
                f"${(p * 37 + r * 13) % 9500 + 500}",
                f"+{(p + r * 3) % 18}%",
            )
            for c, val in enumerate(vals):
                cmds.append(f"BT {font} 9 Tf {col_x[c] + 6} {ty} Td ({val}) Tj ET")

        stream_bytes = zlib.compress("\n".join(cmds).encode("latin-1"), 6)
        page_dict = (
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            f"/Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content_num} 0 R >>"
        ).encode("ascii")
        content_obj = (
            f"<< /Length {len(stream_bytes)} /Filter /FlateDecode >>\nstream\n".encode("ascii")
            + stream_bytes
            + b"\nendstream"
        )
        objs.append(page_dict)
        objs.append(content_obj)

    # Chapter outlines
    outline_nums = []
    first_outline = len(objs) + 1
    for ch in range(chapters):
        num = first_outline + ch
        outline_nums.append(num)
        target_page = page_obj_nums[ch * 10]
        prev_s = f" /Prev {num - 1} 0 R" if ch > 0 else ""
        next_s = f" /Next {num + 1} 0 R" if ch + 1 < chapters else ""
        objs.append(
            f"<< /Title (Chapter {ch + 1}: Regional Breakdown) /Parent 5 0 R{prev_s}{next_s} /Dest [{target_page} 0 R /Fit] >>".encode("ascii")
        )

    objs[0] = b"<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>"
    kids = " ".join(f"{n} 0 R" for n in page_obj_nums)
    objs[1] = f"<< /Type /Pages /Kids [{kids}] /Count {num_pages} >>".encode("ascii")
    objs[4] = f"<< /Type /Outlines /First {outline_nums[0]} 0 R /Last {outline_nums[-1]} 0 R /Count {chapters} >>".encode("ascii")

    return write_pdf(objs)


with open(os.path.join(out, "large-document.pdf"), "wb") as f:
    f.write(build_large_pdf())


# ---------------------------------------------------------------------------
# 6. Large Markdown document (~250 KB, headings, tables, code fences, lists)
# ---------------------------------------------------------------------------
def build_large_markdown():
    lines = ["# Operational Engineering Handbook", ""]
    for sec in range(1, 121):
        lines.append(f"## Section {sec:03d}: Subsystem Architecture and Metrics")
        lines.append("")
        lines.append(
            f"This section tracks **quarterly latency** and *memory budgets* for service `svc-{sec:03d}` "
            f"with unique marker `mdtoken{sec:03d}` and [reference anchor](#section-{sec:03d}-subsystem-architecture-and-metrics)."
        )
        lines.append("")
        for b in range(1, 6):
            lines.append(
                f"- Item {sec}.{b}: Validate throughput target `{(sec * 13 + b * 7) % 950 + 50} ops/s` across worker pool {b}."
            )
        lines.append("")
        lines.append("| Region | Throughput | P95 Latency | Status |")
        lines.append("| --- | ---: | ---: | --- |")
        for r, reg in enumerate(("North", "South", "East", "West"), 1):
            lines.append(
                f"| {reg} | {(sec * 19 + r * 31) % 8000 + 1000} | {(sec * 3 + r * 5) % 45 + 5} ms | OK |"
            )
        lines.append("")
        lines.append("```ts")
        lines.append(f"export function scoreService{sec:03d}(samples: number[]): number {{")
        lines.append("  if (!samples.length) return 0")
        lines.append("  return samples.reduce((acc, v) => acc + v, 0) / samples.length")
        lines.append("}")
        lines.append("```")
        lines.append("")
    return "\n".join(lines).encode("utf-8")


with open(os.path.join(out, "large-notes.md"), "wb") as f:
    f.write(build_large_markdown())

# A short note: the first 4 sections of the handbook.
with open(os.path.join(out, "normal-notes.md"), "wb") as f:
    f.write(build_large_markdown().split(b"## Section 005", 1)[0])


def build_math_notes():
    formulas = [
        r"\frac{a+b}{c}",
        r"\sum_{i=1}^{n} i^2 = \frac{n(n+1)(2n+1)}{6}",
        r"x = \frac{-b \pm \sqrt{b^2-4ac}}{2a}",
        r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        r"\lim_{x \to 0} \frac{\sin x}{x} = 1",
    ]
    lines = ["# Notes with equations", ""]
    for k in range(15):
        f = formulas[k % len(formulas)]
        lines.append(f"Paragraph {k}: the inline term ${f}$ appears in running text, with marker `mathtoken{k:02d}`.")
        lines.append("")
        lines.append(f"$$ {formulas[(k + 2) % len(formulas)]} $$")
        lines.append("")
    return "\n".join(lines).encode("utf-8")


# A note with 30 equations, inline and on their own lines.
with open(os.path.join(out, "equations-notes.md"), "wb") as f:
    f.write(build_math_notes())


# ---------------------------------------------------------------------------
# 7. Image-heavy Word document (24 pages, 16 embedded PNGs) + 12 batch PNGs
# ---------------------------------------------------------------------------
def build_image_heavy_docx():
    num_images = 16
    num_pages = 24
    parts = []
    doc_rels = []
    for i in range(1, num_images + 1):
        parts.append((f"word/media/image{i}.png", make_png(420, 280, i + 10)))
        doc_rels.append((f"rIdImg{i}", R_IMG, f"media/image{i}.png"))

    body = []
    cx = 420 * 9525
    cy = 280 * 9525
    for p in range(1, num_pages + 1):
        img_i = ((p - 1) % num_images) + 1
        body.append(
            f'<w:p><w:r><w:rPr><w:b/><w:sz w:val="32"/></w:rPr>'
            f'<w:t>Exhibit {p:02d}: Visual Performance Summary</w:t></w:r></w:p>'
        )
        for k in range(3):
            body.append(
                para(
                    f"Exhibit {p:02d} paragraph {k + 1}: Deterministic layout prose with token imgdoc{p:02d}p{k} "
                    f"describing quarterly export pipelines, font subsetting, and raster image embedding."
                )
            )
        page_break = '<w:r><w:br w:type="page"/></w:r>' if p < num_pages else ""
        body.append(
            f'<w:p><w:r><w:drawing>'
            f'<wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0">'
            f'<wp:extent cx="{cx}" cy="{cy}"/>'
            f'<wp:docPr id="{p}" name="Picture {p}"/>'
            f'<a:graphic xmlns:a="{A}"><a:graphicData uri="{PIC}">'
            f'<pic:pic xmlns:pic="{PIC}">'
            f'<pic:nvPicPr><pic:cNvPr id="{p}" name="image{img_i}.png"/><pic:cNvPicPr/></pic:nvPicPr>'
            f'<pic:blipFill><a:blip r:embed="rIdImg{img_i}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>'
            f'<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>'
            f'<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>'
            f'</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>'
            f'{page_break}</w:p>'
        )

    ct = (
        f'{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Default Extension="png" ContentType="image/png"/>'
        f'<Override PartName="/word/document.xml" ContentType="{MAIN_CT}"/>'
        '</Types>'
    )
    all_parts = [
        ("[Content_Types].xml", ct),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        ("word/_rels/document.xml.rels", rels(doc_rels)),
        (
            "word/document.xml",
            f'{DECL}<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{"".join(body)}<w:sectPr/></w:body></w:document>',
        ),
    ] + parts
    return zipped(all_parts)


with open(os.path.join(out, "image-heavy.docx"), "wb") as f:
    f.write(build_image_heavy_docx())

img_dir = os.path.join(out, "images")
os.makedirs(img_dir, exist_ok=True)
for idx in range(1, 13):
    with open(os.path.join(img_dir, f"img{idx:02d}.png"), "wb") as f:
        f.write(make_png(640, 420, idx + 40))


# ---------------------------------------------------------------------------
# 8. 24-page structured vector PDF for PDF -> DOCX conversion benchmarks
# ---------------------------------------------------------------------------
def dense_layout():
    # A shaded 200 by 30 grid with each horizontal rule drawn in segments.
    grid = []
    for row in range(200):
        for col in range(30):
            x, y = 24 + 36 * col, 24 + 12 * row
            grid.append(f"0.9 0.95 1 rg {x} {y} 36 12 re f")
            if col % 5 == 0:
                grid.append(f"0 g BT /F1 8 Tf {x+3} {y+3} Td ({row}.{col}) Tj ET")
    for row in range(201):
        for part in range(9):
            grid.append(f"0 g {24+120*part} {24+12*row} 120 0.5 re f")
    for col in range(31):
        grid.append(f"{24+36*col} 24 0.5 2400 re f")
    # Use small type in the sidebar so these columns read as prose, not another table.
    columns = [f"BT /F1 {6 if c == 0 else 8.5} Tf {24+135*c} {2420-10*r} Td (Column {c} sample line {r:03d}) Tj ET"
               for c in range(8) for r in range(240)]
    # Separated triangles form rows of icons with a label between groups.
    icons = []
    for row in range(30):
        y = 30 + row * 48
        for col in range(24):
            x = 24 + col * 44
            icons.append(f"{x} {y} m {x+24} {y} l {x+12} {y+24} l h f")
        icons.append(f"BT /F1 8 Tf 533 {y+8} Td (X) Tj ET")
    return [grid, columns, icons]


def build_convert_pdf(dense=False):
    pages = dense_layout() if dense else []
    num_pages = len(pages) if dense else 24
    size = "1128 2448" if dense else "612 792"
    objs = [None, None, None, None]
    objs[2] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"
    objs[3] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>"
    page_nums = []
    for p in range(1, num_pages + 1):
        pnum = len(objs) + 1
        cnum = pnum + 1
        page_nums.append(pnum)
        if dense:
            cmds = pages[p-1]
        else:
            cmds = [
                f"BT /F2 15 Tf 54 736 Td (Conversion Report Section {p:02d}) Tj ET",
            ]
            y = 700
            for line in range(16):
                txt = f"Paragraph {line + 1} on page {p:02d}: Quarterly conversion telemetry and layout reconstruction token conv{p:02d}l{line:02d}."
                cmds.append(f"BT /F1 10 Tf 54 {y} Td ({txt}) Tj ET")
                y -= 18
        stream_bytes = zlib.compress("\n".join(cmds).encode("latin-1"), 6)
        objs.append(
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {size}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {cnum} 0 R >>".encode("ascii")
        )
        objs.append(
            f"<< /Length {len(stream_bytes)} /Filter /FlateDecode >>\nstream\n".encode("ascii")
            + stream_bytes
            + b"\nendstream"
        )
    return pdf_pages(objs, page_nums)


with open(os.path.join(out, "convert-sample.pdf"), "wb") as f:
    f.write(build_convert_pdf())

with open(os.path.join(out, "dense-layout.pdf"), "wb") as f:
    f.write(build_convert_pdf(dense=True))


# ---------------------------------------------------------------------------
# 9. A normal-sized paper: 12 pages of two columns, Times 10pt with bold
#    headings, the right column written first, for selecting text
# ---------------------------------------------------------------------------
def build_normal_paper(tagged=False, layered=False):
    num_pages = 12
    words = ("residual networks learn identity mappings with shortcut connections that "
             "make deeper models easier to optimize and gain accuracy from depth while "
             "the training error of plain networks grows as layers are added").split()
    objs = [None, None, None, None]
    objs[2] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>"
    objs[3] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Times-Bold >>"
    page_nums = []
    for p in range(1, num_pages + 1):
        pnum = len(objs) + 1
        cnum = pnum + 1
        page_nums.append(pnum)
        columns = []
        for col, x in ((0, 54), (1, 318)):
            cmds = []
            y = 738
            for line in range(60):
                if line % 15 == 0:
                    cmds.append(f"BT /F2 11 Tf {x} {y} Td ({p}.{col * 4 + line // 15 + 1} Section heading on page {p}) Tj ET")
                else:
                    start = (p * 31 + col * 17 + line * 7) % len(words)
                    text = " ".join(words[(start + k) % len(words)] for k in range(8))
                    cmds.append(f"BT /F1 10 Tf {x} {y} Td ({text}) Tj ET")
                y -= 11.5
            columns.append(cmds)
        cmds = columns[1] + columns[0] + [f"BT /F1 9 Tf 300 30 Td ({p}) Tj ET"]
        annots = ""
        layers = ""
        if layered:
            # The columns each in a layer, a hidden one with remarks, and a combination of the two columns'.
            remarks = [f"BT /F1 8 Tf {x} {y} Td (Remark {y} for the next draft) Tj ET" for x in (200, 460) for y in range(90, 740, 60)]
            cmds = [f"/OC /L{i} BDC {' '.join(c)} EMC" for i, c in enumerate([columns[1], columns[0], remarks, [cmds[-1]]])]
            # They come after the pages, which take two objects each.
            at = 5 + 2 * num_pages
            layers = f" /Properties << {' '.join(f'/L{i} {at + i} 0 R' for i in range(4))} >>"
        if tagged:
            # Each line its own marked paragraph, a note with a reply, two highlights with comments,
            # an attached file and a link.
            cmds = [f"/P << /MCID {i} >> BDC {c} EMC" for i, c in enumerate(cmds)]
            first = len(objs) + 3
            box = lambda y: f"/F 4 /Rect [54 {y} 294 {y + 12}] /P {pnum} 0 R /T (Reviewer) /M (D:20260301100000Z)"
            quad = lambda y: f"/C [1 1 0] /QuadPoints [54 {y + 12} 294 {y + 12} 54 {y} 294 {y}]"
            notes = [
                f"<< /Type /Annot /Subtype /Text {box(700)} /NM (a{p}) /Contents (Is this figure right?) >>",
                f"<< /Type /Annot /Subtype /Text {box(700)} /NM (b{p}) /Contents (Yes, checked against the table.) /IRT {first} 0 R >>",
                f"<< /Type /Annot /Subtype /Highlight {box(600)} {quad(600)} /NM (c{p}) /Contents (Shorten this.) >>",
                f"<< /Type /Annot /Subtype /Highlight {box(500)} {quad(500)} /NM (d{p}) /Contents (Add a source.) >>",
                f"<< /Type /Annot /Subtype /FileAttachment {box(400)} /NM (e{p}) /FS << /Type /Filespec /F (table{p}.csv) /UF (table{p}.csv) /EF << /F {first + 5} 0 R >> >> >>",
            ]
            # A link kept in the page's list itself, which PDFium only makes an object when it draws the page.
            link = "<< /Type /Annot /Subtype /Link /Rect [318 400 378 412] /Border [0 0 0] /A << /S /URI /URI (https://example.com) >> >>"
            annots = " /Annots [" + " ".join(f"{first + i} 0 R" for i in range(5)) + f" {link}]"
        stream_bytes = zlib.compress("\n".join(cmds).encode("latin-1"), 6)
        objs.append(
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R /F2 4 0 R >>{layers} >> /Contents {cnum} 0 R{annots} >>".encode("ascii")
        )
        objs.append(f"<< /Length {len(stream_bytes)} /Filter /FlateDecode >>\nstream\n".encode("ascii") + stream_bytes + b"\nendstream")
        if tagged:
            objs.extend(n.encode("ascii") for n in notes)
            objs.append(b"<< /Type /EmbeddedFile /Length 8 >>\nstream\na,b\n1,2\n\nendstream")
    if tagged:
        # Packed objects, as most new files have, so they're looked through for layers.
        objs.append(b"<< /Type /ObjStm /N 1 /First 5 /Length 9 >>\nstream\n1000 0 null\nendstream")
    catalog = "/Pages 2 0 R"
    if layered:
        objs.extend(f"<< /Type /OCG /Name ({name}) >>".encode("ascii") for name in ("Right column", "Left column", "Remarks"))
        objs.append(f"<< /Type /OCMD /OCGs [{at} 0 R {at + 1} 0 R] /P /AnyOn >>".encode("ascii"))
        listed = f"{at} 0 R {at + 1} 0 R {at + 2} 0 R"
        catalog += f" /OCProperties << /OCGs [{listed}] /D << /Order [{listed}] /OFF [{at + 2} 0 R] >> >>"
    objs[0] = f"<< /Type /Catalog {catalog} >>".encode("ascii")
    kids = " ".join(f"{n} 0 R" for n in page_nums)
    objs[1] = f"<< /Type /Pages /Kids [{kids}] /Count {num_pages} >>".encode("ascii")
    return write_pdf(objs)


# Formulas in TeX's own fonts, which only TeX makes.
with open(os.path.join(os.path.dirname(__file__), "../samples/formulas.pdf"), "rb") as src, open(os.path.join(out, "formulas.pdf"), "wb") as f:
    f.write(src.read())

with open(os.path.join(out, "normal-paper.pdf"), "wb") as f:
    f.write(build_normal_paper())

with open(os.path.join(out, "reviewed-paper.pdf"), "wb") as f:
    f.write(build_normal_paper(tagged=True))

with open(os.path.join(out, "layered-paper.pdf"), "wb") as f:
    f.write(build_normal_paper(layered=True))


# ---------------------------------------------------------------------------
# 10. Word document and PowerPoint deck with TIFF, EMF and WMF pictures
#     for measuring Rust/WASM vs JS picture decoding (speed and memory).
# ---------------------------------------------------------------------------
def make_tiff(width, height, seed, deflate=True):
    """Deterministic RGB TIFF (uncompressed or Adobe Deflate)."""
    raw = rgb_pixels(width, height, seed)
    return tiff_bytes(width, height, raw, 3, 8, deflate)


def tiff_bytes(width, height, raw, samples, depth, deflate):
    payload = zlib.compress(bytes(raw), 6) if deflate else bytes(raw)
    compression = 8 if deflate else 1
    num_entries = 10
    ifd_off = 8
    bps_off = ifd_off + 2 + num_entries * 12 + 4
    data_off = bps_off + (6 if samples == 3 else 0)
    entries = [
        (256, 4, 1, width),
        (257, 4, 1, height),
        (258, 3, samples, bps_off if samples == 3 else depth),
        (259, 3, 1, compression),
        (262, 3, 1, 2 if samples == 3 else 1),
        (273, 4, 1, data_off),
        (277, 3, 1, samples),
        (278, 4, 1, height),
        (279, 4, 1, len(payload)),
        (284, 3, 1, 1),
    ]
    buf = bytearray()
    buf += b"II" + struct.pack("<HIH", 42, ifd_off, num_entries)
    for tag, ty, count, val in entries:
        buf += struct.pack("<HHII", tag, ty, count, val)
    buf += struct.pack("<I", 0)
    if samples == 3:
        buf += struct.pack("<HHH", depth, depth, depth)
    buf += payload
    return bytes(buf)


# Letter page at 300 dpi. Vary the ink and spacing on each line. The packed
# version has two padding bits at the end of every row.
def scan_pixels(depth):
    width, height = 2550, 3300
    paper = bytearray(b"\xff" * width * height)
    for y in range(160, height - 160, 54):
        for x in range(160, width - 200, 24):
            n = (x * 17 + y * 31) % 97
            if n < 18:
                continue
            stroke = bytes([n + 100]) + bytes([n]) * (3 + n % 10)
            for row in range(y, y + 20 + n % 12):
                start = row * width + x
                paper[start:start + len(stroke)] = stroke
    if depth == 1:
        packed = bytearray()
        stride = (width + 7) // 8
        bits = b"0" * 128 + b"1" * 128
        for start in range(0, len(paper), width):
            row = paper[start:start + width].translate(bits)
            packed.extend((int(row, 2) << (stride * 8 - width)).to_bytes(stride, "big"))
        paper = packed
    return width, height, paper


def build_scanned_pdf(width, height, paper, num_pages=20):
    # A scanned report without any text: each page is a 300 dpi picture of its own.
    draw = b"q 612 0 0 792 0 0 cm /Im Do Q"
    objs = [None, None, f"<< /Length {len(draw)} >>\nstream\n".encode() + draw + b"\nendstream"]
    pages = []
    for i in range(num_pages):
        z = zlib.compress(bytes([i]) * 64 + bytes(paper[64:]), 6)
        pages.append(len(objs) + 1)
        objs.append((f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 3 0 R "
                     f"/Resources << /XObject << /Im {len(objs) + 2} 0 R >> >> >>").encode())
        objs.append((f"<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceGray "
                     f"/BitsPerComponent 1 /Filter /FlateDecode /Length {len(z)} >>\nstream\n").encode()
                    + z + b"\nendstream")
    return pdf_pages(objs, pages)


for name, depth in [("bilevel", 1), ("gray", 8)]:
    scan = scan_pixels(depth)
    with open(os.path.join(out, name + ".tif"), "wb") as f:
        f.write(tiff_bytes(*scan, 1, depth, True))
    if depth == 1:
        with open(os.path.join(out, "scanned-report.pdf"), "wb") as f:
            f.write(build_scanned_pdf(*scan))
with open(os.path.join(out, "rgb.tif"), "wb") as f:
    f.write(make_tiff(2048, 1536, 5, deflate=False))


def make_emf(width, height, seed, rects=120):
    """Deterministic EMF vector chart with many filled bars and grid rectangles."""
    def rec(rec_type, *ints):
        return struct.pack(f"<II{len(ints)}i", rec_type, 8 + len(ints) * 4, *ints)

    null_pen = -0x7FFFFFF8  # 0x80000008 as signed i32
    body = [rec(37, null_pen)]
    for i in range(rects):
        r = (seed * 53 + i * 29) & 0xFF
        g = (seed * 97 + i * 43) & 0xFF
        b = (seed * 31 + i * 67) & 0xFF
        colorref = r | (g << 8) | (b << 16)
        handle = (i % 16) + 1
        if i >= 16:
            body.append(rec(40, handle))
        body.append(rec(39, handle, 0, colorref, 0))
        body.append(rec(37, handle))
        x0 = (i * 19 + seed * 7) % max(1, width - 20)
        y0 = (i * 13 + seed * 11) % max(1, height - 20)
        x1 = min(width, x0 + 18 + (i % 30))
        y1 = min(height, y0 + 14 + (i % 24))
        body.append(rec(43, x0, y0, x1, y1))
    body.append(rec(14, 0, 16, 20))

    body_bytes = b"".join(body)
    frame_w = round(width * 2540 / 96)
    frame_h = round(height * 2540 / 96)
    header = bytearray(88)
    struct.pack_into("<II4i4i", header, 0, 1, 88, 0, 0, width - 1, height - 1, 0, 0, frame_w, frame_h)
    struct.pack_into("<IIIIH", header, 40, 0x464D4520, 0x10000, 88 + len(body_bytes), len(body) + 1, 18)
    struct.pack_into("<4i", header, 72, 1024, 768, 271, 203)
    return bytes(header) + body_bytes


def make_wmf(width, height, seed, rects=80):
    """Deterministic placeable WMF drawing with filled rectangles."""
    def rec(fn, *words):
        return struct.pack(f"<IH{len(words)}H", 3 + len(words), fn, *(w & 0xFFFF for w in words))

    records = [
        rec(0x020B, 0, 0),
        rec(0x020C, height, width),
        rec(0x02FA, 5, 0, 0, 0, 0),  # PS_NULL pen in slot 0
        rec(0x012D, 0),
    ]
    for i in range(rects):
        r = (seed * 41 + i * 37) & 0xFF
        g = (seed * 73 + i * 19) & 0xFF
        b = (seed * 59 + i * 83) & 0xFF
        colorref = r | (g << 8) | (b << 16)
        if i > 0:
            records.append(rec(0x01F0, 1))
        records.append(rec(0x02FC, 0, colorref & 0xFFFF, (colorref >> 16) & 0xFFFF, 0))
        records.append(rec(0x012D, 1))
        x0 = (i * 17 + seed * 5) % max(1, width - 20)
        y0 = (i * 11 + seed * 9) % max(1, height - 20)
        x1 = min(width, x0 + 20 + (i % 26))
        y1 = min(height, y0 + 16 + (i % 20))
        records.append(rec(0x041B, y1, x1, y0, x0))
    records.append(rec(0x0000))

    rec_bytes = b"".join(records)
    total_words = 9 + len(rec_bytes) // 2
    max_rec = max(len(r) // 2 for r in records)
    header = struct.pack("<HHHIHIH", 1, 9, 0x0300, total_words, 2, max_rec, 0)
    placeable = bytearray(22)
    struct.pack_into("<IHhhhhHIH", placeable, 0, 0x9AC6CDD7, 0, 0, 0, width, height, 96, 0, 0)
    checksum = 0
    for i in range(0, 20, 2):
        checksum ^= struct.unpack_from("<H", placeable, i)[0]
    struct.pack_into("<H", placeable, 20, checksum)
    return bytes(placeable) + header + rec_bytes


def build_media_picture_assets():
    """Shared TIFF, EMF and WMF pictures (both small inline and larger worker-sized)."""
    return [
        ("pic01.tif", "image/tiff", make_tiff(640, 480, 1, deflate=False), 320, 240),
        ("pic02.tif", "image/tiff", make_tiff(640, 480, 2, deflate=True), 320, 240),
        ("pic03.tif", "image/tiff", make_tiff(1200, 900, 3, deflate=True), 360, 270),
        ("pic04.tif", "image/tiff", make_tiff(1200, 900, 4, deflate=False), 360, 270),
        ("pic05.emf", "image/x-emf", make_emf(400, 300, 5, rects=150), 320, 240),
        ("pic06.emf", "image/x-emf", make_emf(400, 300, 6, rects=300), 320, 240),
        ("pic07.emf", "image/x-emf", make_emf(600, 400, 7, rects=4500), 360, 240),
        ("pic08.emf", "image/x-emf", make_emf(480, 320, 8, rects=250), 320, 214),
        ("pic09.wmf", "image/x-wmf", make_wmf(360, 240, 9, rects=100), 320, 214),
        ("pic10.wmf", "image/x-wmf", make_wmf(360, 240, 10, rects=160), 320, 214),
        ("pic11.wmf", "image/x-wmf", make_wmf(420, 280, 11, rects=220), 320, 214),
        ("pic12.wmf", "image/x-wmf", make_wmf(420, 280, 12, rects=180), 320, 214),
    ]


def build_media_pictures_docx(assets):
    parts = []
    doc_rels = []
    body = []
    for i, (name, _mime, data, w, h) in enumerate(assets, 1):
        rid = f"rIdPic{i}"
        parts.append((f"word/media/{name}", data))
        doc_rels.append((rid, R_IMG, f"media/{name}"))
        cx = w * 9525
        cy = h * 9525
        page_break = '<w:r><w:br w:type="page"/></w:r>' if (i % 2 == 0 and i < len(assets)) else ""
        body.append(para(f"Figure {i}: {name}"))
        body.append(
            f'<w:p><w:r><w:drawing>'
            f'<wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0">'
            f'<wp:extent cx="{cx}" cy="{cy}"/>'
            f'<wp:docPr id="{i}" name="{name}"/>'
            f'<a:graphic xmlns:a="{A}"><a:graphicData uri="{PIC}">'
            f'<pic:pic xmlns:pic="{PIC}">'
            f'<pic:nvPicPr><pic:cNvPr id="{i}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr>'
            f'<pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>'
            f'<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>'
            f'<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>'
            f'</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>'
            f'{page_break}</w:p>'
        )

    ct = (
        f'{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Default Extension="tif" ContentType="image/tiff"/>'
        '<Default Extension="emf" ContentType="image/x-emf"/>'
        '<Default Extension="wmf" ContentType="image/x-wmf"/>'
        f'<Override PartName="/word/document.xml" ContentType="{MAIN_CT}"/>'
        '</Types>'
    )
    return zipped([
        ("[Content_Types].xml", ct),
        ("_rels/.rels", rels([("rId1", OD, "word/document.xml")])),
        ("word/_rels/document.xml.rels", rels(doc_rels)),
        ("word/document.xml", f'{DECL}<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{"".join(body)}<w:sectPr/></w:body></w:document>'),
    ] + parts)


def build_media_pictures_pptx(assets):
    master_xml = (
        f'{DECL}<p:sldMaster xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}">'
        '<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>'
        '<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>'
        '<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>'
        '</p:sldMaster>'
    )
    layout_xml = (
        f'{DECL}<p:sldLayout xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}" type="blank">'
        '<p:cSld name="Blank"><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld></p:sldLayout>'
    )

    overrides = [
        ("/ppt/presentation.xml", PRES_CT),
        ("/ppt/slideMasters/slideMaster1.xml", MASTER_CT),
        ("/ppt/slideLayouts/slideLayout1.xml", LAYOUT_CT),
    ]
    pres_rels = [("rIdM1", R_MASTER, "slideMasters/slideMaster1.xml")]
    sld_ids = []
    parts = [
        ("_rels/.rels", rels([("rId1", OD, "ppt/presentation.xml")])),
        ("ppt/slideMasters/slideMaster1.xml", master_xml),
        ("ppt/slideMasters/_rels/slideMaster1.xml.rels", rels([("rId1", R_LAYOUT, "../slideLayouts/slideLayout1.xml")])),
        ("ppt/slideLayouts/slideLayout1.xml", layout_xml),
        ("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels([("rId1", R_MASTER, "../slideMasters/slideMaster1.xml")])),
    ]
    for name, _mime, data, _w, _h in assets:
        parts.append((f"ppt/media/{name}", data))

    # Pair assets across 6 slides so slide 1 starts with a TIFF + EMF.
    pairs = [(assets[0], assets[4]), (assets[1], assets[5]), (assets[2], assets[6]), (assets[3], assets[7]), (assets[8], assets[9]), (assets[10], assets[11])]
    for s_idx, pair in enumerate(pairs, 1):
        s_rels = [("rId1", R_LAYOUT, "../slideLayouts/slideLayout1.xml")]
        pics = []
        for p_idx, (name, _mime, _data, w, h) in enumerate(pair):
            rid = f"rIdImg{p_idx + 1}"
            s_rels.append((rid, R_IMAGE, f"../media/{name}"))
            x = 457200 + p_idx * 5800000
            y = 1200000
            cx = w * 14000
            cy = h * 14000
            pics.append(
                f'<p:pic><p:nvPicPr><p:cNvPr id="{10 + p_idx}" name="{name}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>'
                f'<p:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>'
                f'<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>'
                f'<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>'
            )
        slide_xml = (
            f'{DECL}<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}">'
            f'<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>'
            f'{"".join(pics)}</p:spTree></p:cSld></p:sld>'
        )
        parts.append((f"ppt/slides/slide{s_idx}.xml", slide_xml))
        parts.append((f"ppt/slides/_rels/slide{s_idx}.xml.rels", rels(s_rels)))
        overrides.append((f"/ppt/slides/slide{s_idx}.xml", SLIDE_CT))
        rid_slide = f"rIdS{s_idx}"
        pres_rels.append((rid_slide, R_SLIDE, f"slides/slide{s_idx}.xml"))
        sld_ids.append(f'<p:sldId id="{255 + s_idx}" r:id="{rid_slide}"/>')

    pres_xml = (
        f'{DECL}<p:presentation xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}">'
        '<p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rIdM1"/></p:sldMasterIdLst>'
        f'<p:sldIdLst>{"".join(sld_ids)}</p:sldIdLst>'
        '<p:sldSz cx="12192000" cy="6858000" type="screen16x9"/><p:notesSz cx="6858000" cy="9144000"/>'
        '</p:presentation>'
    )
    parts.append(("ppt/presentation.xml", pres_xml))
    parts.append(("ppt/_rels/presentation.xml.rels", rels(pres_rels)))
    ct = (
        f'{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Default Extension="tif" ContentType="image/tiff"/>'
        '<Default Extension="emf" ContentType="image/x-emf"/>'
        '<Default Extension="wmf" ContentType="image/x-wmf"/>'
        + "".join(f'<Override PartName="{p}" ContentType="{t}"/>' for p, t in overrides)
        + '</Types>'
    )
    parts.append(("[Content_Types].xml", ct))
    return zipped(parts)


# Distinct runs exercise text rasterization rather than overlay reuse.
with open(os.path.join(out, "cjk.docx"), "wb") as f:
    f.write(docx("".join(para(f"東京支店の売上報告書 第{i}号", i % 20 == 19 and i < 199) for i in range(200))))
with open(os.path.join(out, "scan.tif"), "wb") as f:
    f.write(make_tiff(1200, 900, 3))

_media_assets = build_media_picture_assets()
with open(os.path.join(out, "media-pictures.docx"), "wb") as f:
    f.write(build_media_pictures_docx(_media_assets))
with open(os.path.join(out, "media-pictures.pptx"), "wb") as f:
    f.write(build_media_pictures_pptx(_media_assets))


# ---------------------------------------------------------------------------
# 11. Photo-heavy 24-page PDF (embedded raster XObjects) and >1 MP PNGs
#     for catching PDF viewer page-cache bloat and ImageSet thumbnail memory.
# ---------------------------------------------------------------------------
def build_photo_pdf():
    num_pages = 24
    num_photos = 12
    img_w, img_h = 800, 600
    objs = [None, None, None]
    objs[2] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"

    img_obj_nums = []
    for k in range(num_photos):
        raw = rgb_pixels(img_w, img_h, k + 70)
        z = zlib.compress(bytes(raw), 1)
        img_obj_nums.append(len(objs) + 1)
        objs.append(
            (
                f"<< /Type /XObject /Subtype /Image /Width {img_w} /Height {img_h} "
                f"/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {len(z)} >>\nstream\n"
            ).encode("ascii")
            + z
            + b"\nendstream"
        )

    page_nums = []
    for p in range(1, num_pages + 1):
        img_num = img_obj_nums[(p - 1) % num_photos]
        pnum = len(objs) + 1
        cnum = pnum + 1
        page_nums.append(pnum)
        cmds = (
            f"BT /F1 14 Tf 48 744 Td (Photo Exhibit Page {p:02d} of {num_pages}) Tj ET\n"
            f"q 516 0 0 387 48 320 cm /Im1 Do Q\n"
            f"BT /F1 10 Tf 48 290 Td (Caption for photo page {p:02d}: raster cache and scrolling memory check.) Tj ET\n"
        )
        stream_bytes = zlib.compress(cmds.encode("latin-1"), 6)
        objs.append(
            (
                f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
                f"/Resources << /Font << /F1 3 0 R >> /XObject << /Im1 {img_num} 0 R >> >> "
                f"/Contents {cnum} 0 R >>"
            ).encode("ascii")
        )
        objs.append(
            f"<< /Length {len(stream_bytes)} /Filter /FlateDecode >>\nstream\n".encode("ascii")
            + stream_bytes
            + b"\nendstream"
        )

    return pdf_pages(objs, page_nums)


with open(os.path.join(out, "photo-document.pdf"), "wb") as f:
    f.write(build_photo_pdf())


def build_dense_grid():
    # One short cell per line segment. Every vertical gap is a possible column cut.
    cells = [f"1 0 0 1 {10 + col * 16} {580 - row * 14} Tm ({(col + row) % 10}) Tj"
             for row in range(40) for col in range(200)]
    data = zlib.compress(("BT /F1 6 Tf\n" + "\n".join(cells) + "\nET").encode())
    return pdf_pages([
        None, None,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 3220 600] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        f"<< /Filter /FlateDecode /Length {len(data)} >>\nstream\n".encode() + data + b"\nendstream",
    ], [3])


def build_jpeg_album():
    # One JPEG per page, with the same JFIF header and a distinct JPEG comment.
    with open(os.path.join(os.path.dirname(__file__), "../../../crates/office-pdf/tests/fixtures/pixels.jpg"), "rb") as f:
        pixels = f.read()
    draw = b"q 300 0 0 300 0 0 cm /Im Do Q"
    objs = [None, None, f"<< /Length {len(draw)} >>\nstream\n".encode() + draw + b"\nendstream"]
    pages = []
    for i in range(1024):
        comment = b" " * 640 + struct.pack(">I", i) * 128
        jpeg = pixels[:20] + b"\xff\xfe" + struct.pack(">H", len(comment) + 2) + comment + pixels[20:]
        pages.append(len(objs) + 1)
        objs.append((f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 3 0 R "
                     f"/Resources << /XObject << /Im {len(objs) + 2} 0 R >> >> >>").encode())
        objs.append((f"<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB "
                     f"/BitsPerComponent 8 /Filter /DCTDecode /Length {len(jpeg)} >>\nstream\n").encode()
                    + jpeg + b"\nendstream")
    return pdf_pages(objs, pages)


def object_streams_pdf(objs):
    # The objects (1-based, as bytes) in a PDF that keeps its small ones in object streams, 200 to
    # a stream, with a cross-reference stream, as tax forms and most PDFs written since 2005 are.
    small = [n for n, o in enumerate(objs, 1) if b"\nstream\n" not in o]
    body = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    rows = {}
    for n, o in enumerate(objs, 1):
        if n in small:
            continue
        rows[n] = (1, len(body), 0)
        body += f"{n} 0 obj\n".encode("ascii") + o + b"\nendobj\n"
    next_num = len(objs) + 1
    for start in range(0, len(small), 200):
        group = small[start:start + 200]
        data = bytearray()
        index = []
        for k, n in enumerate(group):
            index.append(f"{n} {len(data)}")
            rows[n] = (2, next_num, k)
            data += objs[n - 1] + b"\n"
        head = (" ".join(index) + "\n").encode("ascii")
        packed = zlib.compress(bytes(head + data), 6)
        rows[next_num] = (1, len(body), 0)
        body += f"{next_num} 0 obj\n<< /Type /ObjStm /N {len(group)} /First {len(head)} /Filter /FlateDecode /Length {len(packed)} >>\nstream\n".encode("ascii") + packed + b"\nendstream\nendobj\n"
        next_num += 1
    xref_num = next_num
    rows[xref_num] = (1, len(body), 0)
    table = bytearray()
    for n in range(xref_num + 1):
        kind, field, last = rows.get(n, (0, 0, 65535 if n == 0 else 0))
        table += bytes([kind]) + field.to_bytes(4, "big") + last.to_bytes(2, "big")
    packed = zlib.compress(bytes(table), 6)
    xref_pos = len(body)
    body += (f"{xref_num} 0 obj\n<< /Type /XRef /Size {xref_num + 1} /W [1 4 2] /Root 1 0 R /Filter /FlateDecode /Length {len(packed)} >>\nstream\n").encode("ascii") + packed + b"\nendstream\nendobj\n"
    body += f"startxref\n{xref_pos}\n%%EOF\n".encode("ascii")
    return bytes(body)


def build_form_pdf(num_pages=80, filled_pages=50, object_streams=False):
    # An 80-page application form for counting and filling fields. Each page has six text fields,
    # a check box, a combo box and a list box, which the Form section counts, and a push button and
    # a read-only field, which it doesn't. One "applicant" field has a widget on every page and
    # counts once. Links, highlights, notes, squares and ink sit beside the fields. The first
    # `filled_pages` pages are filled in. The rest are empty and add a group of three radio
    # buttons, whose unpicked buttons Next empty stops at. The last page has a signature field.
    # The Form section reads "451 of 751 filled".
    objs = [None, None, None]
    objs[2] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"

    def add(body):
        objs.append(body if isinstance(body, bytes) else body.encode("latin-1"))
        return len(objs)

    def stream(content):
        data = content.encode("latin-1")
        return b"<< /Length %d >>\nstream\n" % len(data) + data + b"\nendstream"

    box_off = add(stream("0.5 w 1 1 16 16 re S"))
    box_on = add(stream("0.5 w 1 1 16 16 re S 4 4 m 14 14 l 14 4 m 4 14 l S"))
    dot_on = add(stream("0.5 w 9 9 7 0 360 re S 6 6 6 6 re f"))
    applicant = add("")  # filled in once its widgets exist
    fields = [applicant]
    applicant_kids = []
    page_nums = []
    states = ["Alberta", "British Columbia", "Manitoba", "Ontario", "Quebec"]
    tags = ["Urgent", "Review", "Archive", "Follow up"]
    for p in range(1, num_pages + 1):
        filled = p <= filled_pages
        content = add(stream(
            f"BT /F1 16 Tf 48 744 Td (Application form, page {p} of {num_pages}) Tj ET\n"
            + "".join(f"BT /F1 10 Tf 48 {700 - k * 34} Td (Answer {k + 1}) Tj ET\n" for k in range(6))
            + f"BT /F1 9 Tf 48 60 Td (See https://example.com/form/{p} and the notes beside each field.) Tj ET"
        ))
        page = add("")
        page_nums.append(page)
        annots = []
        ref = f"/P {page} 0 R"
        kid = add(f"<< /Type /Annot /Subtype /Widget /Parent {applicant} 0 R /Rect [360 740 560 760] {ref} /F 4 >>")
        applicant_kids.append(kid)
        annots.append(kid)
        for k in range(6):
            value = f"Answer {k + 1} on page {p}" if filled else ""
            n = add(f"<< /Type /Annot /Subtype /Widget /FT /Tx /T (p{p}.answer{k}) /V ({value}) /DA (/F1 10 Tf 0 g) "
                    f"/Rect [140 {694 - k * 34} 420 {714 - k * 34}] {ref} /F 4 >>")
            fields.append(n)
            annots.append(n)
        on = "/Yes" if filled else "/Off"
        n = add(f"<< /Type /Annot /Subtype /Widget /FT /Btn /T (p{p}.agree) /V {on} /AS {on} "
                f"/AP << /N << /Yes {box_on} 0 R /Off {box_off} 0 R >> >> /Rect [440 694 458 712] {ref} /F 4 >>")
        fields.append(n)
        annots.append(n)
        if not filled:
            radio = add("")
            fields.append(radio)
            kids = []
            for c, name in enumerate(("A", "B", "C")):
                state = "/Off"
                kid_num = add(f"<< /Type /Annot /Subtype /Widget /Parent {radio} 0 R /AS {state} "
                              f"/AP << /N << /{name} {dot_on} 0 R /Off {box_off} 0 R >> >> "
                              f"/Rect [{440 + c * 24} 660 {458 + c * 24} 678] {ref} /F 4 >>")
                kids.append(kid_num)
                annots.append(kid_num)
            objs[radio - 1] = (f"<< /FT /Btn /Ff 49152 /T (p{p}.choice) /V /Off "
                               f"/Kids [{' '.join(f'{k} 0 R' for k in kids)}] >>").encode("latin-1")
        opts = " ".join(f"({s})" for s in states)
        value = f"/V ({states[p % len(states)]}) " if filled else ""
        n = add(f"<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (p{p}.province) {value}/Opt [{opts}] "
                f"/DA (/F1 10 Tf 0 g) /Rect [440 620 560 640] {ref} /F 4 >>")
        fields.append(n)
        annots.append(n)
        opts = " ".join(f"({s})" for s in tags)
        value = f"/V ({tags[p % len(tags)]}) " if filled else ""
        n = add(f"<< /Type /Annot /Subtype /Widget /FT /Ch /T (p{p}.tags) {value}/Opt [{opts}] "
                f"/DA (/F1 10 Tf 0 g) /Rect [440 540 560 610] {ref} /F 4 >>")
        fields.append(n)
        annots.append(n)
        n = add(f"<< /Type /Annot /Subtype /Widget /FT /Btn /Ff 65536 /T (p{p}.reset) /Rect [440 500 520 520] {ref} /F 4 >>")
        fields.append(n)
        annots.append(n)
        n = add(f"<< /Type /Annot /Subtype /Widget /FT /Tx /Ff 1 /T (p{p}.reference) /V () /DA (/F1 10 Tf 0 g) "
                f"/Rect [140 470 420 490] {ref} /F 4 >>")
        fields.append(n)
        annots.append(n)
        if p == num_pages:
            n = add(f"<< /Type /Annot /Subtype /Widget /FT /Sig /T (signature) /Rect [140 400 420 450] {ref} /F 4 >>")
            fields.append(n)
            annots.append(n)
        for k in range(3):
            annots.append(add(f"<< /Type /Annot /Subtype /Link /Rect [{48 + k * 120} 56 {160 + k * 120} 70] /Border [0 0 0] "
                              f"/A << /S /URI /URI (https://example.com/form/{p}/{k}) >> >>"))
        for k in range(2):
            y = 700 - k * 34
            annots.append(add(f"<< /Type /Annot /Subtype /Highlight /Rect [46 {y - 2} 110 {y + 12}] /C [1 1 0] /F 4 "
                              f"/QuadPoints [46 {y + 12} 110 {y + 12} 46 {y - 2} 110 {y - 2}] /Contents (Check answer {k + 1}) >>"))
        annots.append(add(f"<< /Type /Annot /Subtype /Text /Rect [570 740 590 760] /Contents (Note for page {p}) /F 4 /Open false >>"))
        annots.append(add(f"<< /Type /Annot /Subtype /Square /Rect [36 30 576 780] /C [0.8 0.8 0.8] /F 4 >>"))
        annots.append(add(f"<< /Type /Annot /Subtype /Ink /Rect [430 420 560 460] /C [0 0 1] /F 4 "
                          f"/InkList [[432 430 470 455 510 425 558 450]] >>"))
        objs[page - 1] = (f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> "
                          f"/Contents {content} 0 R /Annots [{' '.join(f'{a} 0 R' for a in annots)}] >>").encode("latin-1")
    objs[applicant - 1] = (f"<< /FT /Tx /T (applicant) /V (Jordan Rivera) /DA (/F1 10 Tf 0 g) "
                           f"/Kids [{' '.join(f'{k} 0 R' for k in applicant_kids)}] >>").encode("latin-1")
    objs[0] = (f"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{' '.join(f'{n} 0 R' for n in fields)}] "
               f"/NeedAppearances true /DA (/F1 10 Tf 0 g) /DR << /Font << /F1 3 0 R >> >> >> >>").encode("latin-1")
    kids = " ".join(f"{n} 0 R" for n in page_nums)
    objs[1] = f"<< /Type /Pages /Kids [{kids}] /Count {len(page_nums)} >>".encode("ascii")
    if object_streams:
        return object_streams_pdf(objs)
    return write_pdf(objs)


with open(os.path.join(out, "form-document.pdf"), "wb") as f:
    f.write(build_form_pdf())
# The same form with its small objects in object streams, which a save has to keep that way.
with open(os.path.join(out, "form-objects.pdf"), "wb") as f:
    f.write(build_form_pdf(object_streams=True))
with open(os.path.join(out, "dense-grid.pdf"), "wb") as f:
    f.write(build_dense_grid())
with open(os.path.join(out, "jpeg-album.pdf"), "wb") as f:
    f.write(build_jpeg_album())

large_img_dir = os.path.join(out, "images-large")
os.makedirs(large_img_dir, exist_ok=True)
for idx in range(1, 7):
    with open(os.path.join(large_img_dir, f"photo{idx:02d}.png"), "wb") as f:
        f.write(make_png(1400, 1000, idx + 90, level=1))


def build_sparse_cf_styles_workbook():
    """A workbook with a far-down sparse row (row 200,000), sparse custom row heights and hidden
    rows, 25 conditional formatting rules (color scales, data bars, icon sets, formula CFVOs,
    top10, aboveAverage, duplicates, cellIs, expressions), and 100 pre-existing styles."""
    main_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
    sheet_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
    styles_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"
    ws_rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"
    styles_rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles"

    # 100 pre-existing fills/xfs + 4 dxfs so bulk formatting exercises StyleSheet deduplication.
    fills = ['<fill><patternFill patternType="none"/></fill>', '<fill><patternFill patternType="gray125"/></fill>']
    xfs = ['<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>']
    for i in range(1, 100):
        rgb = f"FF{(80 + (i * 17) % 160):02X}{(90 + (i * 29) % 150):02X}{(100 + (i * 43) % 140):02X}"
        fills.append(f'<fill><patternFill patternType="solid"><fgColor rgb="{rgb}"/></patternFill></fill>')
        xfs.append(f'<xf numFmtId="0" fontId="0" fillId="{i + 1}" borderId="0" xfId="0" applyFill="1"/>')
    dxfs = [
        '<dxf><font><b/><color rgb="FF006100"/></font><fill><patternFill><bgColor rgb="FFC6EFCE"/></patternFill></fill></dxf>',
        '<dxf><font><color rgb="FF9C0006"/></font><fill><patternFill><bgColor rgb="FFFFC7CE"/></patternFill></fill></dxf>',
        '<dxf><font><i/><color rgb="FF9C6500"/></font><fill><patternFill><bgColor rgb="FFFFEB9C"/></patternFill></fill></dxf>',
        '<dxf><font><b/></font><fill><patternFill><bgColor rgb="FFD9E1F2"/></patternFill></fill></dxf>',
    ]
    styles_xml = (
        f'{DECL}<styleSheet xmlns="{X}">'
        '<fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>'
        f'<fills count="{len(fills)}">{"".join(fills)}</fills>'
        '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>'
        '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
        f'<cellXfs count="{len(xfs)}">{"".join(xfs)}</cellXfs>'
        '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>'
        f'<dxfs count="{len(dxfs)}">{"".join(dxfs)}</dxfs>'
        '</styleSheet>'
    )

    cols_xml = (
        '<cols>'
        '<col min="1" max="1" width="14" customWidth="1"/>'
        '<col min="2" max="7" width="12" customWidth="1"/>'
        '<col min="8" max="8" width="10" customWidth="1"/>'
        '<col min="12" max="12" hidden="1" width="10"/>'
        '</cols>'
    )
    rows = [
        '<row r="1" ht="24" customHeight="1">'
        '<c r="A1" t="inlineStr"><is><t>Item</t></is></c>'
        '<c r="B1" t="inlineStr"><is><t>Score</t></is></c>'
        '<c r="C1" t="inlineStr"><is><t>Growth</t></is></c>'
        '<c r="D1" t="inlineStr"><is><t>Rank</t></is></c>'
        '<c r="E1" t="inlineStr"><is><t>Bucket</t></is></c>'
        '<c r="F1" t="inlineStr"><is><t>Target</t></is></c>'
        '<c r="G1" t="inlineStr"><is><t>Code</t></is></c>'
        '<c r="H1"><v>500</v></c>'
        '<c r="I1" t="inlineStr"><is><t>Notes</t></is></c>'
        '</row>'
    ]
    for r in range(2, 502):
        ht = ' ht="28" customHeight="1"' if r % 40 == 0 else (' hidden="1"' if r % 125 == 0 else '')
        score = ((r * 37) % 500) + 1
        growth = ((r * 53) % 200) - 50
        rank_v = ((r * 19) % 100) + 1
        bucket = (r * 11) % 25
        target_v = ((r * 29) % 400) + 50
        code = f"K{(r * 7) % 60:02d}"
        style = (r % 99) + 1
        rows.append(
            f'<row r="{r}"{ht}>'
            f'<c r="A{r}" s="{style}" t="inlineStr"><is><t>Row {r}</t></is></c>'
            f'<c r="B{r}"><v>{score}</v></c>'
            f'<c r="C{r}"><v>{growth}</v></c>'
            f'<c r="D{r}"><v>{rank_v}</v></c>'
            f'<c r="E{r}"><v>{bucket}</v></c>'
            f'<c r="F{r}"><v>{target_v}</v></c>'
            f'<c r="G{r}" t="inlineStr"><is><t>{code}</t></is></c>'
            '</row>'
        )
    # Far-down sparse sentinel row at 200,000 to exercise sparse Grid/Geometry.
    rows.append('<row r="200000" ht="36" customHeight="1"><c r="A200000" t="inlineStr"><is><t>Footer</t></is></c></row>')

    cf_rules = [
        '<conditionalFormatting sqref="B2:B501"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="percentile" val="50"/><cfvo type="formula" val="$H$1"/><color rgb="FFF8696B"/><color rgb="FFFFEB84"/><color rgb="FF63BE7B"/></colorScale></cfRule></conditionalFormatting>',
        '<conditionalFormatting sqref="C2:C501"><cfRule type="dataBar" priority="2"><dataBar><cfvo type="autoMin"/><cfvo type="autoMax"/><color rgb="FF638EC6"/></dataBar></cfRule></conditionalFormatting>',
        '<conditionalFormatting sqref="D2:D501"><cfRule type="iconSet" priority="3"><iconSet iconSet="3Arrows"><cfvo type="percent" val="0"/><cfvo type="percent" val="33"/><cfvo type="percent" val="67"/></iconSet></cfRule></conditionalFormatting>',
        '<conditionalFormatting sqref="E2:E501"><cfRule type="duplicateValues" dxfId="2" priority="4"/><cfRule type="top10" dxfId="0" priority="5" rank="15"/></conditionalFormatting>',
        '<conditionalFormatting sqref="F2:F501"><cfRule type="aboveAverage" dxfId="3" priority="6"/><cfRule type="cellIs" dxfId="1" priority="7" operator="lessThan"><formula>100</formula></cfRule></conditionalFormatting>',
        '<conditionalFormatting sqref="G2:G501"><cfRule type="containsText" dxfId="0" priority="8" operator="containsText" text="K0"><formula>NOT(ISERROR(SEARCH("K0",G2)))</formula></cfRule></conditionalFormatting>',
    ]
    # Add 18 more column/row-scoped rules across distant columns/rows to exercise spatial rule indexing.
    for idx in range(18):
        row_start = 1000 + idx * 50
        row_end = row_start + 40
        prio = 10 + idx
        cf_rules.append(
            f'<conditionalFormatting sqref="B{row_start}:G{row_end}">'
            f'<cfRule type="expression" dxfId="{idx % 4}" priority="{prio}"><formula>B{row_start}&gt;100</formula></cfRule>'
            '</conditionalFormatting>'
        )

    sheet_xml = f'{DECL}<worksheet xmlns="{X}">{cols_xml}<sheetData>{"".join(rows)}</sheetData>{"".join(cf_rules)}</worksheet>'
    return zipped([
        ("[Content_Types].xml", types([("/xl/workbook.xml", main_ct), ("/xl/worksheets/sheet1.xml", sheet_ct), ("/xl/styles.xml", styles_ct)])),
        ("_rels/.rels", rels([("rId1", OD, "xl/workbook.xml")])),
        ("xl/workbook.xml", f'{DECL}<workbook xmlns="{X}" xmlns:r="{R}"><sheets><sheet name="Sparse" sheetId="1" r:id="rId1"/></sheets></workbook>'),
        ("xl/_rels/workbook.xml.rels", rels([("rId1", ws_rel, "worksheets/sheet1.xml"), ("rId2", styles_rel, "styles.xml")])),
        ("xl/worksheets/sheet1.xml", sheet_xml),
        ("xl/styles.xml", styles_xml),
    ])


with open(os.path.join(out, "sparse-cf-styles.xlsx"), "wb") as f:
    f.write(build_sparse_cf_styles_workbook())

print(out)
