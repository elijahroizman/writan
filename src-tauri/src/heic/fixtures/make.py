# Makes the HEIC pictures heic/mod.rs tests with: `python3 make.py` in this folder, with Pillow
# and pillow-heif installed. Like an iPhone's photos, the turned ones say how to turn twice: in
# the HEIF container (irot, imir) and in their EXIF orientation.

import struct
from PIL import Image, ImageCms
import pillow_heif

pillow_heif.register_heif_opener()


def stored():
    """48 × 32: red on the left, blue on the right, and a green square in the top-left corner."""
    im = Image.new('RGB', (48, 32), (0, 0, 255))
    im.paste((255, 0, 0), (0, 0, 24, 32))
    im.paste((0, 255, 0), (0, 0, 8, 8))
    return im


def with_exif_orientation(path, orientation):
    """pillow-heif writes EXIF orientation 1 once the container turns the picture; an iPhone doesn't."""
    data = bytearray(open(path, 'rb').read())
    for entry, value in ((b'\x01\x12\x00\x03\x00\x00\x00\x01', struct.pack('>H', orientation)), (b'\x12\x01\x03\x00\x01\x00\x00\x00', struct.pack('<H', orientation))):
        at = data.find(entry)
        if at >= 0:
            data[at + 8 : at + 10] = value
            open(path, 'wb').write(data)
            return
    raise SystemExit(f'{path}: no EXIF orientation to change')


def turned(path, orientation):
    exif = Image.Exif()
    exif[0x0112] = orientation
    stored().save(path, format='HEIF', quality=95, exif=exif.tobytes())
    with_exif_orientation(path, orientation)


def s15(v):
    return struct.pack('>i', round(v * 65536))


def tag(sig, body):
    return sig, body + b'\0' * (-len(body) % 4)


def display_p3():
    """An ICC v2 profile for Display P3: its primaries adapted to D50, and the sRGB curve."""
    xyz = lambda x, y, z: b'XYZ \0\0\0\0' + s15(x) + s15(y) + s15(z)
    curve = [round(65535 * ((i / 1023) / 12.92 if i / 1023 <= 0.04045 else (((i / 1023) + 0.055) / 1.055) ** 2.4)) for i in range(1024)]
    trc = b'curv\0\0\0\0' + struct.pack('>I', len(curve)) + struct.pack(f'>{len(curve)}H', *curve)
    name = b'Display P3\0'
    desc = b'desc\0\0\0\0' + struct.pack('>I', len(name)) + name + b'\0' * 12 + b'\0' * 67
    tags = [
        tag(b'desc', desc),
        tag(b'cprt', b'text\0\0\0\0No copyright\0'),
        tag(b'wtpt', xyz(0.9642, 1.0, 0.8249)),
        tag(b'rXYZ', xyz(0.5151, 0.2412, -0.0011)),
        tag(b'gXYZ', xyz(0.2920, 0.6922, 0.0419)),
        tag(b'bXYZ', xyz(0.1571, 0.0666, 0.7841)),
        tag(b'rTRC', trc),
        tag(b'gTRC', trc),
        tag(b'bTRC', trc),
    ]
    offset = 128 + 4 + 12 * len(tags)
    table, bodies = b'', b''
    for sig, body in tags:
        table += sig + struct.pack('>II', offset + len(bodies), len(body))
        bodies += body
    size = offset + len(bodies)
    header = struct.pack('>I', size) + b'\0' * 4 + bytes([2, 0x10, 0, 0]) + b'mntrRGB XYZ ' + b'\0' * 12 + b'acsp' + b'\0' * 24
    header += b'\0' * 4 + s15(0.9642) + s15(1.0) + s15(0.8249) + b'\0' * 48
    assert len(header) == 128
    return header + struct.pack('>I', len(tags)) + table + bodies


turned('turned.heic', 6)
turned('mirrored.heic', 5)
p3 = display_p3()
open('/tmp/display-p3.icc', 'wb').write(p3)
Image.new('RGB', (16, 16), (230, 60, 40)).save('p3.heic', format='HEIF', quality=95, icc_profile=p3)
