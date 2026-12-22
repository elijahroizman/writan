#!/usr/bin/env python3
"""Makes shadows.pptx: a slide of four shapes, each with a red shadow 20 pixels right and down of it. Python stdlib only."""
import os
import zipfile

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


def rels(kind, target):
    return f'{XML}<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{R}/{kind}" Target="{target}"/></Relationships>'


shapes = ''.join(shape(i, preset) for i, preset in enumerate(['rect', 'roundRect', 'ellipse', 'star5']))
parts = {
    '[Content_Types].xml': f'{XML}<Types xmlns="{PKG}/content-types">'
    '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>'
    f'<Override PartName="/ppt/presentation.xml" ContentType="{TYPE}.presentation.main+xml"/>'
    f'<Override PartName="/ppt/slides/slide1.xml" ContentType="{TYPE}.slide+xml"/></Types>',
    '_rels/.rels': rels('officeDocument', 'ppt/presentation.xml'),
    'ppt/presentation.xml': f'{XML}<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>',
    'ppt/_rels/presentation.xml.rels': rels('slide', 'slides/slide1.xml'),
    'ppt/slides/slide1.xml': f'{XML}<p:sld xmlns:a="{A}" xmlns:r="{R}" xmlns:p="{P}"><p:cSld><p:spTree>'
    f'<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld></p:sld>',
}
with zipfile.ZipFile(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'shadows.pptx'), 'w') as out:
    for name, text in parts.items():
        out.writestr(zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0)), text, zipfile.ZIP_DEFLATED)
