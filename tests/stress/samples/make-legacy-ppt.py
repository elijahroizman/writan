# The old PowerPoint samples (crates/office-ppt-wasm, tests/stress/ui/legacy-ppt.mjs), written record
# by record from [MS-PPT] and [MS-CFB]. Python stdlib only:
#   python3 tests/stress/samples/make-legacy-ppt.py
import os, struct, sys
out = sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__))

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
    fat_at = len(sectors)
    fat.append(0xFFFFFFFD)
    assert len(fat) <= 128
    sectors.append(u32(*fat, *[0xFFFFFFFF] * (128 - len(fat))))
    header = bytes.fromhex('d0cf11e0a1b11ae1') + bytes(16) + struct.pack('<HHHHH6sIIIIIIIIII', 62, 3, 0xFFFE, 9, 6, b'', 0, 1, directory, 0, 4096, 0xFFFFFFFE, 0, 0xFFFFFFFE, 0, fat_at)
    return header + u32(*[0xFFFFFFFF] * 108) + b''.join(sectors)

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

files = {
    # On the second slide the title is empty, so the body is the slide's second text but its first text record.
    # The title's shape is gone, as in real decks.
    'legacy.ppt': deck([['Quarterly results', 'Sales rose in the north'], ['', 'The plan for next year\rHire two people']]),
    # PowerPoint 95 used the same stream name for another format, in which there are no slides to find.
    'legacy-no-slides.ppt': compound([('Current User', b'\0'), ('PowerPoint Document', atom(0x0001, bytes(4088)))]),
}
for name, data in files.items():
    open(os.path.join(out, name), 'wb').write(data)
