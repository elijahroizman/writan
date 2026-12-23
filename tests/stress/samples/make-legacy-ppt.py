# The old PowerPoint samples (crates/office-ppt-wasm, tests/stress/ui/legacy-ppt.mjs), written record
# by record from [MS-PPT], [MS-ODRAW] and [MS-CFB]. Python stdlib only:
#   python3 tests/stress/samples/make-legacy-ppt.py
# tests/stress/perf/generate.py makes a longer deck with `design_deck`.
import os, struct, sys, zlib

atom = lambda kind, data, instance=0, version=0: struct.pack('<HHI', instance << 4 | version, kind, len(data)) + data
box = lambda kind, *children, instance=0: atom(kind, b''.join(children), instance, 15)
u32 = lambda *n: struct.pack(f'<{len(n)}I', *n)

def outline(kind, text):
    """A placeholder's text in the slide list. An empty one has a header and its spelling state, and no text record at all."""
    header = atom(0x0F9F, u32(kind), kind)
    return header + (atom(0x0FA8, text.encode('latin1')) if text else b'') + atom(0x0FAA, struct.pack('<IIH', 1, 1, 0))

def shape(id, index):
    """A placeholder, whose text is the slide's outline text at `index`."""
    return box(0xF004, atom(0xF00A, u32(id, 0xA00), 1, 2), box(0xF00D, atom(0x0F9E, u32(index))))

def slide(texts):
    group = box(0xF004, atom(0xF009, u32(0, 0, 0, 0), 0, 1), atom(0xF00A, u32(1024, 5), 0, 2))
    shapes = box(0xF003, group, *(shape(1025 + i, i) for i, text in enumerate(texts) if text))
    return box(0x03EE, atom(0x03EF, u32(1, 0x0E0D, 0, 0x80000000, 0, 7), 0, 2), box(0x040C, box(0xF002, shapes)))

def compound(streams):
    """A compound file, each stream padded to 4096 bytes or more so that none goes in the small-stream area."""
    streams = [(name, data.ljust(4096, b'\0')) for name, data in streams]
    sectors, fat = [], []
    def add(data):
        first = len(sectors)
        parts = [data[i:i + 512].ljust(512, b'\0') for i in range(0, len(data), 512)]
        sectors.extend(parts)
        fat.extend([*range(first + 1, first + len(parts)), 0xFFFFFFFE])
        return first
    def entry(name, kind, start, size, child=0xFFFFFFFF, right=0xFFFFFFFF):
        raw = (name + '\0').encode('utf-16le')
        return raw.ljust(64, b'\0') + struct.pack('<HBBIII16sIQQIQ', len(raw), kind, 1, 0xFFFFFFFF, right, child, b'', 0, 0, 0, start, size)
    entries = [entry('Root Entry', 5, 0xFFFFFFFE, 0, child=1)]
    for i, (name, data) in enumerate(streams):
        entries.append(entry(name, 2, add(data), len(data), right=i + 2 if i + 1 < len(streams) else 0xFFFFFFFF))
    directory = add(b''.join(entries))
    # The allocation table has its own sectors in it.
    first, tables = len(sectors), 1
    while (len(fat) + tables) > tables * 128:
        tables += 1
    assert tables <= 109
    fat += [0xFFFFFFFD] * tables
    fat += [0xFFFFFFFF] * (tables * 128 - len(fat))
    sectors += [u32(*fat[i * 128:(i + 1) * 128]) for i in range(tables)]
    header = bytes.fromhex('d0cf11e0a1b11ae1') + bytes(16) + struct.pack('<HHHHH6sIIIIIIIII', 62, 3, 0xFFFE, 9, 6, b'', 0, tables, directory, 0, 4096, 0xFFFFFFFE, 0, 0xFFFFFFFE, 0)
    return header + u32(*range(first, first + tables), *[0xFFFFFFFF] * (109 - tables)) + b''.join(sectors)

def deck(slides):
    listed = b''.join(atom(0x03F3, u32(i + 2, 4, len(texts), 256 + i, 0)) + b''.join(outline(kind, t) for kind, t in enumerate(texts)) for i, texts in enumerate(slides))
    document = box(0x03E8, atom(0x03E9, bytes(40), 0, 1), box(0x0FF0, listed))
    stream, offsets = document, [0]
    for texts in slides:
        offsets.append(len(stream))
        stream += slide(texts)
    directory = len(stream)
    stream += atom(0x1772, u32(len(offsets) << 20 | 1, *offsets))
    edit = len(stream)
    stream += atom(0x0FF5, u32(256, 0x03000000, 0, directory, 1, len(offsets) + 1, 0))
    # An unknown record as padding, so the records go on to the end of the stream.
    if len(stream) < 4096:
        stream += atom(0x0001, bytes(4096 - 8 - len(stream)))
    user = atom(0x0FF6, u32(20, 0xE391C05F, edit) + struct.pack('<HHBBHI', 0, 1012, 3, 0, 0, 8))
    return compound([('Current User', user), ('PowerPoint Document', stream)])


# ---- a deck with a design ----

i16 = lambda *n: struct.pack(f'<{len(n)}h', *n)
wide = lambda text: text.encode('utf-16le')
RGB = lambda hex: int(hex[4:6] + hex[2:4] + hex[0:2], 16)
SCHEME = lambda i: 0x08000000 | i
FILL, LINE, NO_FILL, NO_LINE = 0x100010, 0x80008, 0x100000, 0x80000

def props(kind=0xF00B, **values):
    """A shape's properties, each named by its number: p181=1. Bytes go after the list."""
    items = sorted((int(k[1:], 16), v) for k, v in values.items())
    head = b''.join(struct.pack('<HI', k | (0x8000 if isinstance(v, bytes) else 0), len(v) if isinstance(v, bytes) else v & 0xFFFFFFFF) for k, v in items)
    return atom(kind, head + b''.join(v for _, v in items if isinstance(v, bytes)), len(items), 3)

def array(size, *items):
    return struct.pack('<HHH', len(items), len(items), size) + b''.join(items)

def drawn(id, kind, at, *more, flags=0, client=b'', child=False, **values):
    """A shape: its number, its type, its box (left, top, right, bottom)."""
    l, t, r, b = at
    anchor = atom(0xF00F, u32(l, t, r, b)) if child else atom(0xF010, i16(t, l, r, b))
    return box(0xF004, atom(0xF00A, u32(id, 0xA00 | flags), kind, 2), props(**values), anchor, *([box(0xF011, client)] if client else []), *more)

def written(kind, text, para=b'', chars=b'', *more):
    """Text in a shape of its own. `para` and `chars` are one run's formatting over all of it."""
    n = u32(len(text) + 1)
    style = atom(0x0FA1, n + (para or i16(0) + u32(0)) + n + (chars or u32(0)))
    return box(0xF00D, atom(0x0F9F, u32(kind)), atom(0x0FA0, wide(text)), style, *more)

placeholder = lambda position, kind: atom(0x0BC3, u32(position) + bytes([kind, 0, 0, 0]))
outlined = lambda index: box(0xF00D, atom(0x0F9E, u32(index)))
scheme = lambda *colors: atom(0x07F0, b''.join(u32(RGB(c)) for c in colors), 1)

def page(kind, atom_data, shapes, background, colors, *more):
    top = box(0xF004, atom(0xF009, u32(0, 0, 0, 0), 0, 1), atom(0xF00A, u32(1, 5), 0, 2))
    behind = box(0xF004, atom(0xF00A, u32(2, 0xC00), 1, 2), props(**background))
    return box(kind, atom_data, box(0x040C, box(0xF002, box(0xF003, top, *shapes), behind)), colors, *more)

def slide_atom(layout, places, master, notes=0, flags=7):
    return atom(0x03EF, u32(layout) + bytes(places).ljust(8, b'\0') + u32(master, notes) + struct.pack('<HH', flags, 0), 0, 2)

def png(side):
    """A picture with something in it: stripes that grow with its size."""
    rows = b''.join(b'\0' + bytes(c for x in range(side) for c in ((x * y) % 256, (x + y) * 3 % 256, x * 255 // side)) for y in range(side))
    chunk = lambda kind, data: struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', side, side, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b'')

COLORS = ['FFFFFF', '202020', '808080', '1F3864', 'D9E2F3', 'C00000', '0563C1', '954F72']
MASTER, TITLES = 0x80000001, 0x80000002

def title_slide(notes=0):
    return page(0x03EE, slide_atom(0, [15, 16], TITLES, notes), [
        drawn(1025, 1, (432, 1342, 5328, 2268), outlined(0), client=placeholder(0, 15), p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1026, 1, (864, 2448, 4896, 3552), outlined(1), client=placeholder(1, 16), p1bf=NO_FILL, p1ff=NO_LINE),
    ], dict(p181=SCHEME(0)), scheme(*COLORS))

def shapes_slide(picture=1):
    """A turned arrow, mirrored as well; a group with an oval and a freeform; a cropped picture with text; a link."""
    corners = [(0, 0), (300, 0), (200, 200), (0, 100)]
    path = dict(p142=300, p143=200, p145=array(8, *(u32(*p) for p in corners)), p146=array(2, *(struct.pack('<H', s) for s in (0x4000, 0x0003, 0x6001, 0x8000))))
    group = box(0xF003,
        box(0xF004, atom(0xF009, u32(0, 0, 1000, 500), 0, 1), atom(0xF00A, u32(1031, 0x201), 0, 2), atom(0xF010, i16(2600, 3200, 5200, 3900))),
        drawn(1032, 3, (0, 0, 400, 500), child=True, p181=SCHEME(4), p1bf=FILL, p1c0=RGB('00B050'), p1cb=25400, p1ce=6, p1ff=LINE),
        drawn(1033, 0, (500, 100, 1000, 400), child=True, p181=RGB('FFC000'), p183=RGB('7030A0'), p180=7, p18b=0, p18c=100, p1bf=FILL, p1ff=NO_LINE, **path))
    click = box(0x0FF2, atom(0x0FF3, u32(0, 1) + bytes([4, 0, 0, 0, 8, 0, 0, 0])))
    link = written(4, 'Read the report', b'', b'', click, atom(0x0FDF, u32(9, 15)))
    return page(0x03EE, slide_atom(1, [13, 14], MASTER), [
        drawn(1027, 1, (288, 173, 5472, 893), outlined(0), client=placeholder(0, 13), p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1028, 1, (288, 1008, 2800, 2500), outlined(1), client=placeholder(1, 14), p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1029, 13, (3600, 1000, 4000, 2200), flags=0x40, p4=90 << 16, p147=14400, p148=2700, p181=RGB('C00000'), p1bf=FILL, p1ff=NO_LINE),
        drawn(1030, 75, (400, 2700, 1400, 3700), written(4, 'North site'), p104=picture, p100=0x4000, p102=0x2000, p380=wide('Stripes\0'), p381=wide('Colored stripes\0'), p1bf=NO_FILL, p1ff=NO_LINE),
        group,
        drawn(1034, 202, (1700, 3400, 3000, 3700), link, p1bf=NO_FILL, p1ff=NO_LINE, p85=2, p87=1),
    ], dict(p181=SCHEME(0)), scheme(*COLORS))

def table_slide(rows=3):
    """A hidden slide in colors of its own, with a table whose top row is one cell, and one cell crossed out."""
    cells = [('Results by region', (0, 0, 3000, 400))]
    for y in range(rows):
        cells += [((('North', 'South', 'West')[y % 3], str(1200 + y * 85), f'{y * 3 + 4}%')[x], (x * 1000, 400 + y * 400, x * 1000 + 1000, 800 + y * 400)) for x in range(3)]
    bottom = 400 + rows * 400
    shapes = [drawn(1040 + i, 1, at, written(4, text), child=True, p181=SCHEME(5) if i == 0 else SCHEME(4), p1bf=FILL, p1ff=NO_LINE, p87=1) for i, (text, at) in enumerate(cells)]
    lines = [(0, y, 3000, y) for y in (0, 400, bottom)] + [(x, 0, x, bottom) for x in (0, 3000)]
    shapes += [drawn(1200 + i, 20, at, child=True, p1c0=RGB('7F7F7F'), p1cb=12700, p1ff=LINE) for i, at in enumerate(lines)]
    shapes.append(drawn(1250, 20, (2000, 400, 3000, 800), flags=0x40, child=True, p1c0=RGB('C00000'), p1ff=LINE))
    group = box(0xF003,
        box(0xF004, atom(0xF009, u32(0, 0, 3000, bottom), 0, 1), atom(0xF00A, u32(1039, 0x201), 0, 2), props(0xF122, p39f=1), atom(0xF010, i16(1100, 1300, 4300, 1100 + bottom))),
        *shapes)
    show = atom(0x03F9, u32(0, 0) + bytes([0, 0]) + struct.pack('<HHH', 4, 0, 0))
    own = ['FFF2CC', '3F3F3F', '808080', '7F6000', 'FFE699', 'ED7D31', '0563C1', '954F72']
    return page(0x03EE, slide_atom(7, [13], MASTER, flags=1), [
        drawn(1027, 1, (288, 173, 5472, 893), outlined(0), client=placeholder(0, 13), p1bf=NO_FILL, p1ff=NO_LINE), group,
    ], dict(p181=SCHEME(0)), scheme(*own), show)

def words_slide(notes=0):
    """Arabic from right to left, and a numbered list, which PowerPoint 2000 and later keep apart."""
    numbered = box(0x1388, box(0x138A, atom(0x0FBA, wide('___PPT9')), atom(0x138B, atom(0x0FAC, u32(0x3000000) + struct.pack('<HHh', 1, 3, 4) + u32(0, 0)))))
    return page(0x03EE, slide_atom(16, [], MASTER, notes), [
        drawn(1035, 202, (2900, 700, 5400, 1300), written(4, 'مرحبا بالعالم', i16(0) + u32(0x200800) + i16(2, 1)), p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1036, 202, (400, 1700, 5400, 2600), written(4, 'Order the parts\rBuild it', i16(0) + u32(1) + i16(1)), client=numbered, p1bf=NO_FILL, p1ff=NO_LINE),
    ], dict(p181=SCHEME(0)), scheme(*COLORS))

def notes_page(text):
    return page(0x03F0, atom(0x03F1, u32(256) + struct.pack('<HH', 7, 0), 0, 1), [
        drawn(1025, 1, (720, 432, 3600, 2592), client=placeholder(0, 11), p1bf=NO_FILL),
        drawn(1026, 1, (576, 2736, 3744, 5328), written(2, text), client=placeholder(1, 12), p1bf=NO_FILL, p1ff=NO_LINE),
    ], dict(p181=SCHEME(0)), scheme(*COLORS))

def design_deck(slides, pictures, notes={}, earlier={}):
    """Slides as (record, its placeholders' texts), pictures as PNG files, notes by the slide's number, and
    the records some slides had before their last edit, which are still in the file."""
    chars = lambda size, bold, color: u32(0x70001 | 0x40000) + i16(bold, 0, size) + u32(color << 24)
    def level(margin, indent, size, bullet=0, align=0, bold=0, color=1):
        return u32(0x2D83 if bullet else 0x2D01) + i16(bool(bullet)) + (i16(bullet) if bullet else b'') + i16(align, 20, margin, indent) + chars(size, bold, color)
    styles = [atom(0x0FA3, i16(1) + level(0, 0, 40, align=1, bold=1, color=3), 0),
              atom(0x0FA3, i16(2) + level(216, 0, 28, 0x2022) + level(468, 288, 24, 0x2013), 1),
              # On title slides: white, and the subtitle in the middle with no bullet.
              atom(0x0FA3, i16(1, 0) + u32(0xD01) + i16(0, 1, 0, 0) + chars(28, 0, 0), 5),
              atom(0x0FA3, i16(1, 0) + u32(0) + chars(44, 1, 0), 6)]
    field = lambda kind, text='*': written(4, text, b'', u32(0x20000) + i16(12), atom(kind, u32(text.index('*'))))
    master = page(0x03F8, slide_atom(1, [1, 2, 7, 9, 8], 0), [
        drawn(1025, 1, (288, 173, 5472, 893), written(0, 'Click to edit Master title style'), client=placeholder(0, 1), p87=1, p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1026, 1, (288, 1008, 5472, 3859), written(1, 'Click to edit Master text styles'), client=placeholder(1, 2), p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1027, 1, (288, 3934, 1632, 4234), field(0x0FF8), client=placeholder(2, 7), p1bf=NO_FILL, p1ff=NO_LINE),
        # With no text to say what goes here, as in some decks.
        drawn(1028, 1, (1968, 3934, 3792, 4234), written(4, ''), client=placeholder(3, 9), p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1029, 1, (4128, 3934, 5472, 4234), field(0x0FD8, 'Page *'), client=placeholder(4, 8), p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1030, 20, (288, 950, 5472, 950), p1c0=SCHEME(5), p1cb=38100, p1ff=LINE),
    ], dict(p180=7, p181=SCHEME(0), p183=SCHEME(4), p18b=0, p18c=100, p1bf=FILL), scheme(*COLORS), *styles)
    titles = page(0x03EE, slide_atom(2, [3, 4], MASTER, flags=2), [
        drawn(1025, 1, (432, 1342, 5328, 2268), written(6, 'Click to edit Master title style'), client=placeholder(0, 3), p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1026, 1, (864, 2448, 4896, 3552), written(5, 'Click to edit Master subtitle style'), client=placeholder(1, 4), p1bf=NO_FILL, p1ff=NO_LINE),
        drawn(1027, 1, (0, 0, 5760, 200), p181=SCHEME(5), p1bf=FILL, p1ff=NO_LINE),
    ], dict(p181=RGB('1F3864'), p1bf=FILL), scheme(*COLORS))

    blips, store = b'', []
    for data in pictures:
        blip = atom(0xF01E, bytes(17) + data, 0x6E0)
        store.append(atom(0xF007, bytes([6, 6]) + bytes(18) + u32(len(blip), 1, len(blips)) + bytes(4), 6, 2))
        blips += blip
    font = lambda name, charset, i: atom(0x0FB7, wide(name).ljust(64, b'\0') + bytes([charset, 0, 4, 34]), i)
    listed = lambda number, id, texts=(): atom(0x03F3, u32(number, 4, len(texts), id, 0)) + b''.join(outline(kind, text) for kind, text in texts)
    first_slide, first_note = 4, 4 + len(slides)
    link = box(0x0FD7, atom(0x0FD3, u32(1)), atom(0x0FBA, wide('report'), 0), atom(0x0FBA, wide('https://example.com/a report'), 1))
    document = box(0x03E8,
        atom(0x03E9, u32(5760, 4320, 4320, 5760, 1, 1, 0, 0) + struct.pack('<HH', 1, 0) + bytes(4), 0, 1),
        box(0x0409, link),
        box(0x03F2, box(0x07D5, font('Arial', 0, 0), font('Symbol', 2, 1)), atom(0x0FA3, i16(1) + level(0, 0, 18), 4)),
        box(0x040B, box(0xF000, atom(0xF006, bytes(16)), atom(0xF001, b''.join(store), len(store), 15))),
        box(0x0FF0, listed(2, MASTER), listed(3, TITLES), instance=1),
        box(0x0FD9, atom(0x0FDA, struct.pack('<HH', 0, 0x28)), atom(0x0FBA, wide('Quarterly review'), 2), instance=3),
        box(0x0FF0, *(listed(first_slide + i, 256 + i, texts) for i, (_, texts) in enumerate(slides))),
        box(0x0FF0, *(listed(first_note + i, 512 + n) for i, n in enumerate(notes)), instance=2))

    stream, last = b'', 0
    def save(objects):
        """Adds records, and where they are: what PowerPoint does each time it saves."""
        nonlocal stream, last
        places = b''
        for number, record in objects:
            places += u32(1 << 20 | number, len(stream))
            stream += record
        directory = len(stream)
        stream += atom(0x1772, places)
        edit = len(stream)
        stream += atom(0x0FF5, u32(256, 0x03000000, last, directory, 1, first_note + len(notes) + 1, 0))
        last = edit
    if earlier:
        save([(first_slide + i, record) for i, record in earlier.items()])
    save([(1, document), (2, master), (3, titles)] + [(first_slide + i, s) for i, (s, _) in enumerate(slides)] + [(first_note + i, notes_page(t)) for i, t in enumerate(notes.values())])
    user = atom(0x0FF6, u32(20, 0xE391C05F, last) + struct.pack('<HHBBHI', 0, 1012, 3, 0, 0, 8))
    return compound([('Current User', user), ('Pictures', blips), ('PowerPoint Document', stream)])

def sample():
    before = page(0x03EE, slide_atom(16, [], MASTER), [drawn(1027, 202, (0, 0, 500, 500), written(4, 'Wording from before the last edit'))], {}, scheme(*COLORS))
    return design_deck([
        (title_slide(notes=512), [(6, 'Quarterly review'), (5, 'Spring results')]),
        (shapes_slide(), [(0, 'What changed'), (1, 'Sales rose in the north\rCosts fell')]),
        (table_slide(), [(0, 'By region')]),
        (words_slide(), []),
    ], [png(64)], notes={0: 'Thank the team first'}, earlier={1: before})

files = {
    # On the second slide the title is empty, so the body is the slide's second text but its first text record.
    # The title's shape is gone, as in real decks.
    'legacy.ppt': deck([['Quarterly results', 'Sales rose in the north'], ['', 'The plan for next year\rHire two people']]),
    # PowerPoint 95 used the same stream name for another format, in which there are no slides to find.
    'legacy-no-slides.ppt': compound([('Current User', b'\0'), ('PowerPoint Document', atom(0x0001, bytes(4088)))]),
    # Its colors, masters, shapes, picture, table, links, notes and an older copy of a slide.
    'legacy-design.ppt': sample(),
}
if __name__ == '__main__':
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__))
    for name, data in files.items():
        open(os.path.join(out, name), 'wb').write(data)
