#!/usr/bin/env python3
"""Makes Writan Sans Narrow, which stands in for Arial Narrow, from the Liberation Sans in src/engine/fonts.

    python3 -m venv /tmp/fonts && /tmp/fonts/bin/pip install 'fonttools[woff]==4.69.1'
    /tmp/fonts/bin/python scripts/narrow-font.py

Arial Narrow is Arial at 82% of its width, so squeezing Arial's twin gives letters as wide as Arial
Narrow's. The widths were checked against those a PDF from NIST lists for the real fonts
(SP 800-53 revision 4, all four styles, Windows-1252). The Open Font License asks for a new name.
"""
import math
from pathlib import Path

from fontTools.misc.roundTools import otRound
from fontTools.subset import Options, Subsetter
from fontTools.ttLib import TTFont

FONTS = Path(__file__).resolve().parent.parent / "src/engine/fonts"
FAMILY = "Writan Sans Narrow"
SQUEEZE = 0.82
# As wide in Arial Narrow as in Arial. The PDF lists the first four. Arrows, math signs, boxes and
# shapes are so in Liberation Sans Narrow, which has Arial Narrow's widths.
# Not the last five: Liberation Sans Narrow has three of them narrow, · is drawn with ∙, and ◌ has
# places for marks, which are squeezed.
UNSQUEEZED = {*map(ord, "°±µ÷℮"), *range(0x2190, 0x2800)} - {*map(ord, "−≡⌐∙◌")}
# In ems, where Arial Narrow's is neither.
OWN_WIDTHS = {"¯": 0.5}
# Its ascent and descent, with no line gap. Arial's are 1854 and 434, and 67 between lines.
ASCENT, DESCENT = 1916, 434
# Latin, Greek and Cyrillic, combining marks, punctuation, currency, symbols and ligatures.
UNICODES = [
    *range(0x20, 0x530), *range(0x1E00, 0x2000), *range(0x2000, 0x2800), *range(0xFB00, 0xFB07), 0xFFFD,
]


def squeeze(font: TTFont) -> None:
    cmap = font.getBestCmap()
    kept = {cmap[c] for c in UNSQUEEZED if c in cmap}
    own = {cmap[ord(c)]: otRound(em * font["head"].unitsPerEm) for c, em in OWN_WIDTHS.items()}
    glyf, hmtx = font["glyf"], font["hmtx"]
    # A sign drawn with a letter or a slash is squeezed with it.
    kept -= {name for name in kept if glyf[name].isComposite() and not kept.issuperset(glyf[name].getComponentNames(glyf))}

    def scale(name: str) -> float:
        return 1.0 if name in kept else SQUEEZE

    for name in font.getGlyphOrder():
        glyph = glyf[name]
        if glyph.isComposite():
            for part in glyph.components:
                if scale(part.glyphName) != scale(name) or hasattr(part, "firstPt"):
                    raise SystemExit(f"{name} is made of parts this can't squeeze")
                (_, across), (down, _) = getattr(part, "transform", ((1, 0), (0, 1)))
                if across or down:
                    raise SystemExit(f"{name} turns {part.glyphName}, which this can't squeeze")
                part.x = otRound(part.x * scale(name))
        elif glyph.numberOfContours > 0:
            glyph.coordinates.scale((scale(name), 1))
            glyph.coordinates.toInt()
    for name in font.getGlyphOrder():
        glyph = glyf[name]
        glyph.recalcBounds(glyf)
        advance = hmtx[name][0]
        hmtx[name] = (own.get(name, otRound(advance * scale(name))), getattr(glyph, "xMin", 0))

    # Kerning and where marks attach.
    seen = set()

    def walk(value) -> None:
        if isinstance(value, list):
            for item in value:
                walk(item)
        elif hasattr(value, "__dict__") and id(value) not in seen:
            seen.add(id(value))
            for field in ("XCoordinate", "XPlacement", "XAdvance"):
                if getattr(value, field, None):
                    setattr(value, field, otRound(getattr(value, field) * SQUEEZE))
            for item in list(vars(value).values()):
                walk(item)

    font["GPOS"].ensureDecompiled(recurse=True)
    walk(font["GPOS"].table)


def rename(font: TTFont, style: str) -> None:
    names = font["name"]
    notice = names.getDebugName(0)
    names.names = []
    postscript = f"{FAMILY.replace(' ', '')}-{style}"
    spaced = style.replace("BoldItalic", "Bold Italic")
    for number, text in {
        0: f"{notice} Squeezed to {SQUEEZE:.0%} of its width for Writan.",
        1: FAMILY,
        2: spaced,
        3: postscript,
        4: f"{FAMILY} {spaced}",
        5: "Version 1.0",
        6: postscript,
        13: "This Font Software is licensed under the SIL Open Font License, Version 1.1.",
        14: "https://openfontlicense.org",
    }.items():
        names.setName(text, number, 3, 1, 0x409)


def make(style: str) -> None:
    # The dates stay the source's, so the same source gives the same files.
    font = TTFont(FONTS / f"LiberationSans-{style}.woff2", recalcTimestamp=False)
    # Hints place points for the full width. GPOS has the kerning too.
    options = Options(hinting=False, layout_features=["*"], notdef_outline=True, legacy_kern=False)
    options.drop_tables += ["FFTM", "kern", "gasp"]
    subsetter = Subsetter(options)
    subsetter.populate(unicodes=UNICODES)
    subsetter.subset(font)
    squeeze(font)
    rename(font, style)

    hhea, os2, post = font["hhea"], font["OS/2"], font["post"]
    hhea.ascent, hhea.descent, hhea.lineGap = ASCENT, -DESCENT, 0
    hhea.caretSlopeRun = otRound(hhea.caretSlopeRun * SQUEEZE)
    os2.usWinAscent, os2.usWinDescent = ASCENT, DESCENT
    os2.usWidthClass = 3
    os2.panose.bProportion = 6
    os2.recalcAvgCharWidth(font)
    post.italicAngle = -round(math.degrees(math.atan(math.tan(math.radians(-post.italicAngle)) * SQUEEZE)), 2)
    post.formatType = 3.0

    font.flavor = "woff2"
    target = FONTS / f"WritanSansNarrow-{style}.woff2"
    font.save(target)
    print(f"{target.name}: {len(font.getBestCmap())} characters, {target.stat().st_size:,} bytes")


for style in ("Regular", "Bold", "Italic", "BoldItalic"):
    make(style)
