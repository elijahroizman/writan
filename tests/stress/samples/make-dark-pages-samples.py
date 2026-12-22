# The dark pages samples (tests/stress/ui/dark-pages.mjs): a Word report, a deck, a workbook and a
# PDF with author colors, fills, a picture and charts. Needs python-docx, python-pptx, openpyxl,
# reportlab and Pillow: python3 tests/stress/samples/make-dark-pages-samples.py
import sys, os
from io import BytesIO
from PIL import Image, ImageDraw
out = sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__))

# A picture: a colorful gradient with shapes, so color changes would show.
img = Image.new('RGB', (480, 270))
d = ImageDraw.Draw(img)
for y in range(270):
    d.line([(0, y), (480, y)], fill=(30 + y // 3, 120 + y // 4, 220 - y // 3))
d.ellipse([300, 40, 440, 180], fill=(255, 200, 40))
d.rectangle([30, 160, 230, 250], fill=(220, 50, 60))
d.rectangle([60, 40, 160, 120], fill=(255, 255, 255))
d.rectangle([80, 60, 140, 100], fill=(0, 0, 0))
def picture():
    b = BytesIO(); img.save(b, 'PNG'); b.seek(0)
    return b

# ── Word
from docx import Document
from docx.shared import RGBColor, Pt, Inches
from docx.enum.text import WD_COLOR_INDEX
from docx.oxml.ns import qn
from docx.oxml import OxmlElement
doc = Document()
h = doc.add_heading('Quarterly report', level=1)
for r in h.runs: r.font.color.rgb = RGBColor(0x1F, 0x38, 0x64)
p = doc.add_paragraph('This report covers the third quarter. Body text is in Word\'s automatic color, ')
r = p.add_run('a dark-blue phrase'); r.font.color.rgb = RGBColor(0x1F, 0x38, 0x64)
p.add_run(', ')
r = p.add_run('a red warning'); r.font.color.rgb = RGBColor(0xC0, 0x00, 0x00); r.bold = True
p.add_run(', ')
r = p.add_run('a highlighted note'); r.font.highlight_color = WD_COLOR_INDEX.YELLOW
p.add_run(', ')
r = p.add_run('a link-blue word'); r.font.color.rgb = RGBColor(0x00, 0x00, 0xFF); r.underline = True
p.add_run(' and ')
r = p.add_run('gray small print'); r.font.color.rgb = RGBColor(0x80, 0x80, 0x80)
p.add_run('.')
doc.add_heading('Results by region', level=2)
t = doc.add_table(rows=4, cols=3)
t.style = 'Table Grid'
rows = [('Region', 'Revenue', 'Change'), ('North', '$1.2M', '+4%'), ('South', '$0.9M', '-2%'), ('Total', '$2.1M', '+1%')]
def shade(cell, hexfill):
    tcPr = cell._tc.get_or_add_tcPr()
    shd = OxmlElement('w:shd'); shd.set(qn('w:val'), 'clear'); shd.set(qn('w:color'), 'auto'); shd.set(qn('w:fill'), hexfill)
    tcPr.append(shd)
for i, row in enumerate(rows):
    for j, text in enumerate(row):
        c = t.cell(i, j); c.text = text
        if i == 0:
            shade(c, '1F3864')
            for r in c.paragraphs[0].runs: r.font.color.rgb = RGBColor(0xFF, 0xFF, 0xFF); r.bold = True
        elif i == 3:
            shade(c, 'D9E2F3')
            for r in c.paragraphs[0].runs: r.bold = True
        elif j == 2 and text.startswith('-'):
            shade(c, 'FCE4D6')
            for r in c.paragraphs[0].runs: r.font.color.rgb = RGBColor(0xC0, 0x00, 0x00)
doc.add_paragraph()
doc.add_picture(picture(), width=Inches(4))
doc.add_paragraph('The picture above keeps its real colors on a dark page.')
for i in range(12):
    doc.add_paragraph('Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.')
doc.save(os.path.join(out, 'dark-pages.docx'))

# ── PowerPoint
from pptx import Presentation
from pptx.util import Inches as PI, Pt as PPt
from pptx.dml.color import RGBColor as PRGB
from pptx.chart.data import CategoryChartData
from pptx.enum.chart import XL_CHART_TYPE
from pptx.enum.shapes import MSO_SHAPE
prs = Presentation(); prs.slide_width = PI(13.333); prs.slide_height = PI(7.5)
blank = prs.slide_layouts[6]
s = prs.slides.add_slide(blank)
tb = s.shapes.add_textbox(PI(0.6), PI(0.4), PI(12), PI(1))
r = tb.text_frame.paragraphs[0].add_run(); r.text = 'Quarterly results'; r.font.size = PPt(40); r.font.bold = True; r.font.color.rgb = PRGB(0x1F, 0x38, 0x64)
tb2 = s.shapes.add_textbox(PI(0.6), PI(1.4), PI(6), PI(1))
r = tb2.text_frame.paragraphs[0].add_run(); r.text = 'Revenue grew in the North and fell in the South.'; r.font.size = PPt(18)
sh = s.shapes.add_shape(MSO_SHAPE.ROUNDED_RECTANGLE, PI(0.6), PI(2.4), PI(3), PI(1.2))
sh.fill.solid(); sh.fill.fore_color.rgb = PRGB(0x44, 0x72, 0xC4); sh.line.color.rgb = PRGB(0x2F, 0x52, 0x8F)
sh.text_frame.text = 'On track'; sh.text_frame.paragraphs[0].runs[0].font.color.rgb = PRGB(0xFF, 0xFF, 0xFF)
sh2 = s.shapes.add_shape(MSO_SHAPE.ROUNDED_RECTANGLE, PI(3.9), PI(2.4), PI(3), PI(1.2))
sh2.fill.solid(); sh2.fill.fore_color.rgb = PRGB(0xFF, 0xF2, 0xCC); sh2.line.color.rgb = PRGB(0x00, 0x00, 0x00)
sh2.text_frame.text = 'Watch costs'; sh2.text_frame.paragraphs[0].runs[0].font.color.rgb = PRGB(0x00, 0x00, 0x00)
s.shapes.add_picture(picture(), PI(0.6), PI(4.0), width=PI(5))
cd = CategoryChartData(); cd.categories = ['Q1', 'Q2', 'Q3']; cd.add_series('North', (1.0, 1.1, 1.2)); cd.add_series('South', (1.0, 0.95, 0.9))
s.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED, PI(7.3), PI(1.4), PI(5.5), PI(5.4), cd)
# A dark slide keeps its colors.
s2 = prs.slides.add_slide(blank)
s2.background.fill.solid(); s2.background.fill.fore_color.rgb = PRGB(0x1F, 0x38, 0x64)
tb = s2.shapes.add_textbox(PI(0.6), PI(3), PI(12), PI(1.5))
r = tb.text_frame.paragraphs[0].add_run(); r.text = 'A dark slide stays as it is'; r.font.size = PPt(44); r.font.color.rgb = PRGB(0xFF, 0xFF, 0xFF)
prs.save(os.path.join(out, 'dark-pages.pptx'))

# ── Excel
from openpyxl import Workbook
from openpyxl.styles import PatternFill, Font, Border, Side
from openpyxl.chart import BarChart, Reference
from openpyxl.drawing.image import Image as XImage
from openpyxl.formatting.rule import DataBarRule
wb = Workbook(); ws = wb.active; ws.title = 'Results'
thin = Side(style='thin', color='000000')
data = [('Region', 'Q1', 'Q2', 'Q3', 'Status'), ('North', 1.0, 1.1, 1.2, 'Up'), ('South', 1.0, 0.95, 0.9, 'Down'), ('East', 0.8, 0.85, 0.9, 'Up'), ('West', 0.7, 0.7, 0.72, 'Flat')]
for i, row in enumerate(data, 1):
    for j, v in enumerate(row, 1):
        c = ws.cell(row=i, column=j, value=v)
        c.border = Border(left=thin, right=thin, top=thin, bottom=thin)
        if i == 1:
            c.fill = PatternFill('solid', fgColor='1F3864'); c.font = Font(bold=True, color='FFFFFF')
        elif v == 'Down':
            c.fill = PatternFill('solid', fgColor='FCE4D6'); c.font = Font(color='C00000', bold=True)
        elif v == 'Up':
            c.fill = PatternFill('solid', fgColor='E2EFDA'); c.font = Font(color='375623')
ws['A7'] = 'Notes in automatic black, '; ws['A8'] = 'a dark-blue note'; ws['A8'].font = Font(color='1F3864', bold=True)
ws['A9'] = 'a yellow-filled cell'; ws['A9'].fill = PatternFill('solid', fgColor='FFFF00')
# Data bars, and cells whose white borders hide the grid.
white = Side(style='thin', color='FFFFFF')
for i in range(11, 15):
    ws.cell(row=i, column=1, value=(i - 10) * 25)
    ws.cell(row=i, column=3, value='white').border = Border(left=white, right=white, top=white, bottom=white)
ws.conditional_formatting.add('A11:A14', DataBarRule(start_type='num', start_value=0, end_type='num', end_value=100, color='638EC6'))
ch = BarChart(); ch.title = 'Revenue'; ch.add_data(Reference(ws, min_col=2, min_row=1, max_col=4, max_row=5), titles_from_data=True); ch.set_categories(Reference(ws, min_col=1, min_row=2, max_row=5))
ws.add_chart(ch, 'G2')
xi = XImage(picture()); xi.width = 320; xi.height = 180; ws.add_image(xi, 'G18')
wb.save(os.path.join(out, 'dark-pages.xlsx'))

# ── PDF
from reportlab.lib.pagesizes import letter
from reportlab.pdfgen import canvas
from reportlab.lib.colors import HexColor
c = canvas.Canvas(os.path.join(out, 'dark-pages.pdf'), pagesize=letter)
W, H = letter
c.setFillColor(HexColor('#1F3864')); c.setFont('Helvetica-Bold', 26); c.drawString(54, H - 80, 'Quarterly report')
c.setFillColor(HexColor('#000000')); c.setFont('Helvetica', 12)
y = H - 115
for line in ['Body text in black. A PDF has no styles, so each pixel is turned over:', 'paper becomes the dark page and black text becomes light.']:
    c.drawString(54, y, line); y -= 18
c.setFillColor(HexColor('#C00000')); c.drawString(54, y, 'A red warning line.'); y -= 18
c.setFillColor(HexColor('#0000FF')); c.drawString(54, y, 'A pure-blue link line.'); y -= 30
c.setFillColor(HexColor('#D9E2F3')); c.setStrokeColor(HexColor('#000000')); c.rect(54, y - 60, 300, 60, fill=1, stroke=1)
c.setFillColor(HexColor('#1F3864')); c.drawString(66, y - 35, 'A light-blue box with a black border')
c.setFillColor(HexColor('#1F3864')); c.rect(370, y - 60, 180, 60, fill=1, stroke=0)
c.setFillColor(HexColor('#FFFFFF')); c.drawString(382, y - 35, 'White on dark blue')
from reportlab.lib.utils import ImageReader
c.drawImage(ImageReader(picture()), 54, y - 330, width=400, height=225)
c.setFillColor(HexColor('#000000')); c.drawString(54, y - 355, 'The picture above keeps its real colors.')
# A logo with see-through corners (a soft mask): the paper around it turns dark with the page.
logo = Image.new('RGBA', (240, 120), (0, 0, 0, 0))
ImageDraw.Draw(logo).ellipse([60, 0, 180, 120], fill=(230, 60, 40, 255))
lb = BytesIO(); logo.save(lb, 'PNG'); lb.seek(0)
c.drawImage(ImageReader(lb), 432, H - 112, width=120, height=60, mask='auto')
c.showPage(); c.save()
