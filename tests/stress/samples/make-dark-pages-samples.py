# dark-pages.pdf: a PDF with colored text, fills and a picture. Needs reportlab and Pillow:
# python3 tests/stress/samples/make-dark-pages-samples.py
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
