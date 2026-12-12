// HEIC photos (iPhones save them) for a web view and system that can't read them: Linux, and Windows
// without the HEIF and HEVC Video Extensions (see heic.ts). They're decoded with libheif (LGPL-3.0)
// compiled to WebAssembly, a chunk of its own loaded the first time a HEIC needs it. It ignores the
// photo's color profile. This runs in heic.ts's worker.

/// <reference path="./libheif.d.ts" />

export interface Pixels {
  data: Uint8ClampedArray<ArrayBuffer>
  width: number
  height: number
}

export async function heicPixels(bytes: Uint8Array): Promise<Pixels> {
  const { default: factory } = await import('libheif-js/libheif-wasm/libheif-bundle.mjs')
  const libheif = factory()
  const decoder = new libheif.HeifDecoder()
  const images = decoder.decode(bytes)
  if (!images.length) throw new Error('This HEIC file has no picture in it.')
  // The others are thumbnails, depth maps and the like.
  const image = images.find((i) => i.is_primary()) ?? images[0]
  try {
    const width = image.get_width()
    const height = image.get_height()
    return await new Promise<Pixels>((resolve, reject) => {
      image.display({ data: new Uint8ClampedArray(width * height * 4), width, height }, (data) => {
        if (data) resolve(data)
        else reject(new Error('Couldn’t decode this HEIC photo.'))
      })
    })
  } finally {
    for (const each of images) each.free()
  }
}
