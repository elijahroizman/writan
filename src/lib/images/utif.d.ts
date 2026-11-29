// The parts of UTIF.js (the `utif` package) that tiff.ts uses; the package ships no types.

declare module 'utif' {
  interface Ifd {
    width: number
    height: number
    [tag: string]: unknown
  }
  const UTIF: {
    decode(buffer: ArrayBuffer): Ifd[]
    decodeImage(buffer: ArrayBuffer, ifd: Ifd, ifds?: Ifd[]): void
    toRGBA8(ifd: Ifd): Uint8Array
  }
  export default UTIF
}
