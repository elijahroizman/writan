#!/usr/bin/env python3
"""Makes shadows.pptx, a slide of four shapes, each with a red shadow 20 pixels right and down of it, and looks.pptx, a
slide with a red picture shown in other colors, in table cells and in a shape, and with text that's red at the top and
blue below, or at the left and right in bent letters outlined in green, and an emoji in such text with a red shadow 20
pixels right and down of it. Python stdlib only."""
import os
import struct
import zipfile
import zlib

A = 'http://schemas.openxmlformats.org/drawingml/2006/main'
R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
P = 'http://schemas.openxmlformats.org/presentationml/2006/main'
PKG = 'http://schemas.openxmlformats.org/package/2006'
TYPE = 'application/vnd.openxmlformats-officedocument.presentationml'
XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
PX = 9525

SHADOW = (
    f'<a:effectLst><a:outerShdw blurRad="{6 * PX}" dist="{round(20 * 2 ** 0.5 * PX)}" dir="2700000" algn="ctr" rotWithShape="0">'
    '<a:srgbClr val="FF0000"/></a:outerShdw></a:effectLst>'
)


def shape(i, preset):
    x, y = 60 + 300 * (i % 2), 60 + 200 * (i // 2)
    return (
        f'<p:sp><p:nvSpPr><p:cNvPr id="{i + 2}" name="{preset}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>'
        f'<a:xfrm><a:off x="{x * PX}" y="{y * PX}"/><a:ext cx="{200 * PX}" cy="{100 * PX}"/></a:xfrm>'
        f'<a:prstGeom prst="{preset}"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="0070C0"/></a:solidFill>{SHADOW}</p:spPr></p:sp>'
    )


def rels(kind, *targets):
    each = ''.join(f'<Relationship Id="rId{i}" Type="{R}/{kind}" Target="{target}"/>' for i, target in enumerate(targets, 1))
    return f'{XML}<Relationships xmlns="{PKG}/relationships">{each}</Relationships>'


def deck(name, slides, pictures=()):
    """`pictures` are each slide's rId1, rId2 and so on."""
    parts = {
        '[Content_Types].xml': f'{XML}<Types xmlns="{PKG}/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>'
        + ('<Default Extension="png" ContentType="image/png"/>' if pictures else '')
        + f'<Override PartName="/ppt/presentation.xml" ContentType="{TYPE}.presentation.main+xml"/>'
        + ''.join(f'<Override PartName="/ppt/slides/slide{n}.xml" ContentType="{TYPE}.slide+xml"/>' for n in range(1, len(slides) + 1)) + '</Types>',
        '_rels/.rels': rels('officeDocument', 'ppt/presentation.xml'),
        'ppt/presentation.xml': f'{XML}<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst>'
        + ''.join(f'<p:sldId id="{255 + n}" r:id="rId{n}"/>' for n in range(1, len(slides) + 1)) + '</p:sldIdLst></p:presentation>',
        'ppt/_rels/presentation.xml.rels': rels('slide', *(f'slides/slide{n}.xml' for n in range(1, len(slides) + 1))),
    }
    for n, shapes in enumerate(slides, 1):
        parts[f'ppt/slides/slide{n}.xml'] = (
            f'{XML}<p:sld xmlns:a="{A}" xmlns:r="{R}" xmlns:p="{P}"><p:cSld><p:spTree>'
            f'<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld></p:sld>'
        )
        if pictures:
            parts[f'ppt/slides/_rels/slide{n}.xml.rels'] = rels('image', *(f'../media/image{i}.png' for i in range(1, len(pictures) + 1)))
    parts.update({f'ppt/media/image{i}.png': data for i, data in enumerate(pictures, 1)})
    with zipfile.ZipFile(os.path.join(os.path.dirname(os.path.abspath(__file__)), name), 'w') as out:
        for part, text in parts.items():
            out.writestr(zipfile.ZipInfo(part, (2026, 1, 1, 0, 0, 0)), text, zipfile.ZIP_DEFLATED)


def picture(color, w=4, h=4):
    """A PNG in one color."""
    chunk = lambda kind, data: struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))
    rows = (b'\0' + bytes(color) * w) * h
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b'')


def frame(x, y, w, h):
    return f'<a:off x="{x * PX}" y="{y * PX}"/><a:ext cx="{w * PX}" cy="{h * PX}"/>'


def fill(how=''):
    return f'<a:blipFill><a:blip r:embed="rId1">{how}</a:blip><a:stretch><a:fillRect/></a:stretch></a:blipFill>'


def halves(angle):
    """Red, then blue from the middle on."""
    stops = ''.join(f'<a:gs pos="{at * 1000}"><a:srgbClr val="{color}"/></a:gs>' for at, color in [(0, 'FF0000'), (50, 'FF0000'), (50, '0000FF'), (100, '0000FF')])
    return f'<a:gradFill><a:gsLst>{stops}</a:gsLst><a:lin ang="{angle * 60000}"/></a:gradFill>'


def looks():
    """Letters are full blocks, so there's color wherever they are."""
    def words(i, x, y, w, h, body, text, look):
        return (
            f'<p:sp><p:nvSpPr><p:cNvPr id="{i}" name="text"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm>{frame(x, y, w, h)}</a:xfrm>'
            f'<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody>{body}<a:p><a:r><a:rPr lang="en-US" sz="6000">{look}'
            f'<a:latin typeface="Arial"/></a:rPr><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>'
        )

    cell = lambda how: f'<a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr>{fill(how)}</a:tcPr></a:tc>'
    return (
        f'<p:pic><p:nvPicPr><p:cNvPr id="2" name="gray"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId1"><a:grayscl/></a:blip>'
        f'<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm>{frame(60, 60, 100, 60)}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>'
        f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="3" name="table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm>{frame(200, 60, 200, 60)}</p:xfrm>'
        f'<a:graphic><a:graphicData uri="{A.rsplit("/", 1)[0]}/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="{100 * PX}"/><a:gridCol w="{100 * PX}"/></a:tblGrid>'
        f'<a:tr h="{60 * PX}">{cell("")}{cell("<a:lum bright=" + chr(34) + "50000" + chr(34) + "/>")}</a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>'
        f'<p:sp><p:nvSpPr><p:cNvPr id="4" name="filled"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm>{frame(440, 60, 100, 60)}</a:xfrm>'
        f'<a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom>{fill()}</p:spPr></p:sp>'
        + words(5, 60, 160, 300, 100, '<a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>', '\u2588\u2588\u2588', halves(90))
        + words(
            6, 440, 160, 200, 100, '<a:bodyPr wrap="none"><a:prstTxWarp prst="textPlain"><a:avLst/></a:prstTxWarp></a:bodyPr>', '\u2588',
            f'<a:ln w="{12 * PX}"><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></a:ln>{halves(0)}',
        )
        + words(7, 60, 300, 300, 100, '<a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>', '\U0001F7E9', halves(90) + SHADOW)
    )


def photos():
    """Pictures as big as a camera's: gray, cropped to an ellipse, filling a shape, over its reflection, and tiled."""
    def photo(i, x, how='', preset='rect', more=''):
        return (
            f'<p:pic><p:nvPicPr><p:cNvPr id="{i}" name="photo"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2">{how}</a:blip>'
            f'<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm>{frame(x, 60, 100, 60)}</a:xfrm><a:prstGeom prst="{preset}"><a:avLst/></a:prstGeom>{more}</p:spPr></p:pic>'
        )

    def filled(i, x, fill):
        return (
            f'<p:sp><p:nvSpPr><p:cNvPr id="{i}" name="filled"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm>{frame(x, 60, 100, 60)}</a:xfrm>'
            f'<a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom>{fill}</p:spPr></p:sp>'
        )

    below = '<a:effectLst><a:reflection stA="100000" endA="100000" endPos="100000" dir="5400000" sy="-100000" algn="bl" rotWithShape="0"/></a:effectLst>'
    return (
        photo(2, 60, '<a:grayscl/>') + photo(3, 200, preset='ellipse') + filled(4, 340, fill().replace('rId1', 'rId2')) + photo(5, 480, more=below)
        + filled(6, 620, '<a:blipFill><a:blip r:embed="rId2"/><a:tile sx="5000" sy="5000"/></a:blipFill>')
    )


deck('shadows.pptx', [''.join(shape(i, preset) for i, preset in enumerate(['rect', 'roundRect', 'ellipse', 'star5']))])
deck('looks.pptx', [looks(), photos()], [picture((200, 0, 0)), picture((200, 0, 0), 1200, 900)])
