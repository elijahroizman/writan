# TEMPORARY (removed before merge): six iPhone-sized HEIC photos, 4032 x 3024, turned a quarter
# (irot and EXIF orientation 6, as an iPhone writes a portrait photo), with a Display P3 profile.
import random, struct, sys
from PIL import Image, ImageFilter
import pillow_heif

pillow_heif.register_heif_opener()
out = sys.argv[1]
icc = Image.open(sys.argv[2]).info['icc_profile']  # src-tauri/src/heic/fixtures/p3.heic's Display P3
random.seed(1)
for n in range(6):
    small = Image.new('RGB', (126, 95))
    px = small.load()
    for x in range(126):
        for y in range(95):
            px[x, y] = (random.randrange(40, 230), random.randrange(40, 230), random.randrange(40, 230))
    photo = small.resize((4032, 3024), Image.BICUBIC).filter(ImageFilter.GaussianBlur(3))
    noise = Image.effect_noise((4032, 3024), 12).convert('RGB')
    photo = Image.blend(photo, noise, 0.08)
    exif = Image.Exif()
    exif[0x0112] = 6
    path = f'{out}/IMG_{n:04}.HEIC'
    photo.save(path, format='HEIF', quality=80, exif=exif.tobytes(), icc_profile=icc)
    data = bytearray(open(path, 'rb').read())
    at = data.find(b'\x01\x12\x00\x03\x00\x00\x00\x01')
    data[at + 8 : at + 10] = struct.pack('>H', 6)
    open(path, 'wb').write(data)
    print(path, len(data))
