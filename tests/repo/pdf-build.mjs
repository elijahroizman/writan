// Small PDFs for tests, as different programs write them.
import { deflateSync } from 'node:zlib'

/** A PDF with a classic cross-reference table. `objects[i]` is object i + 1; `shift` moves every offset in it. */
export function classic(objects, { shift = 0, trailer = '' } = {}) {
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o + shift).padStart(10, '0')} 00000 n \n`).join('')}`
  return Buffer.from(`${out}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R ${trailer} >>\nstartxref\n${xref}\n%%EOF\n`, 'latin1')
}

/**
 * A PDF 1.5 file: objects 1 and 2 and streams in the open, the rest packed in an object stream, and a
 * cross-reference stream with a PNG Up predictor. `encrypt` gives the trailer's /ID and the
 * /Encrypt dictionary, and encrypts a stream's data given its object's number.
 */
export function packed(objects, { trailer = '', encrypt } = {}) {
  const isStream = (o) => /\bstream\n/.test(o)
  const loose = objects.map((o, i) => [i + 1, o]).filter(([n, o]) => n < 3 || isStream(o))
  const inside = objects.map((o, i) => [i + 1, o]).filter(([n, o]) => n >= 3 && !isStream(o))
  let head = ''
  let body = ''
  for (const [n, o] of inside) {
    head += `${n} ${body.length} `
    body += `${o}\n`
  }
  const seal = (num, data) => (encrypt ? encrypt.stream(num, data) : data)
  const streamNum = objects.length + 1
  const encryptNum = objects.length + 2
  const xrefNum = objects.length + (encrypt ? 3 : 2)
  let out = '%PDF-1.7\n'
  const at = []
  const add = (num, text) => {
    at[num] = out.length
    out += `${num} 0 obj\n${text}\nendobj\n`
  }
  const pack = Buffer.from(seal(streamNum, deflateSync(Buffer.from(head + body, 'latin1'))))
  add(streamNum, `<< /Type /ObjStm /N ${inside.length} /First ${head.length} /Filter /FlateDecode /Length ${pack.length} >>\nstream\n${pack.toString('latin1')}\nendstream`)
  for (const [num, o] of loose) {
    const m = isStream(o) && /^([^]*?)\/Length \d+([^]*?)stream\n([^]*)\nendstream$/.exec(o)
    const data = m && seal(num, Buffer.from(m[3], 'latin1'))
    add(num, m ? `${m[1]}/Length ${data.length}${m[2]}stream\n${Buffer.from(data).toString('latin1')}\nendstream` : o)
  }
  if (encrypt) add(encryptNum, encrypt.dict)
  at[xrefNum] = out.length
  const rows = []
  for (let n = 0; n <= xrefNum; n++) {
    const place = inside.findIndex(([num]) => num === n)
    rows.push(n === 0 ? [0, 0, 0] : place >= 0 ? [2, streamNum, place] : [1, at[n], 0])
  }
  // Each row: type (1 byte), offset (4 bytes), index (2 bytes), after a PNG Up filter byte.
  const raw = rows.map((r) => [r[0], (r[1] >>> 24) & 255, (r[1] >>> 16) & 255, (r[1] >>> 8) & 255, r[1] & 255, (r[2] >> 8) & 255, r[2] & 255])
  const up = raw.flatMap((row, y) => [2, ...row.map((v, x) => (v - (y ? raw[y - 1][x] : 0)) & 255)])
  const xref = deflateSync(Buffer.from(up))
  const extra = encrypt ? `${trailer} /ID ${encrypt.id} /Encrypt ${encryptNum} 0 R` : trailer
  out += `${xrefNum} 0 obj\n<< /Type /XRef /Size ${xrefNum + 1} /W [1 4 2] /Root 1 0 R ${extra} /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 7 >> /Length ${xref.length} >>\nstream\n${xref.toString('latin1')}\nendstream\nendobj\n`
  return Buffer.from(`${out}startxref\n${at[xrefNum]}\n%%EOF\n`, 'latin1')
}

/** 128-bit RC4 encryption that opens without a password (revision 3), for `packed`. `md5` and `rc4` are crypt.ts's. */
export function encryption({ md5, rc4 }) {
  const PAD = Uint8Array.from('28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a'.match(/../g), (h) => parseInt(h, 16))
  const hex = (b) => `<${Buffer.from(b).toString('hex')}>`
  const id = Uint8Array.from({ length: 16 }, (_, i) => i + 1)
  const o = Uint8Array.from({ length: 32 }, (_, i) => 200 - i)
  let key = md5(Buffer.concat([PAD, o, Buffer.from([252, 255, 255, 255]), id]))
  for (let i = 0; i < 50; i++) key = md5(key)
  let u = rc4(key, md5(Buffer.concat([PAD, id])))
  for (let i = 1; i <= 19; i++) u = rc4(key.map((b) => b ^ i), u)
  return {
    id: `[${hex(id)} ${hex(id)}]`,
    dict: `<< /Filter /Standard /V 2 /R 3 /Length 128 /P -4 /O ${hex(o)} /U ${hex(Buffer.concat([u, new Uint8Array(16)]))} >>`,
    stream: (num, data) => rc4(md5(Buffer.concat([key, Buffer.from([num & 255, num >> 8, 0, 0, 0])])), data),
  }
}
