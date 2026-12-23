// Encrypted PDFs for the property tests, made without Writan's own crypt.ts: the standard security
// handler's revisions 2 to 4 (RC4 and AES-128) with Node's MD5 and AES, so PDFium, which reads
// them back, checks both sides. The user password is empty and the owner's is "owner".

import { createCipheriv, createHash, randomBytes } from 'node:crypto'

const PAD = Buffer.from('28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a', 'hex')
const md5 = (...parts) => createHash('md5').update(Buffer.concat(parts)).digest()

export function rc4(key, data) {
  const s = [...Array(256).keys()]
  for (let i = 0, j = 0; i < 256; i++) {
    j = (j + s[i] + key[i % key.length]) & 0xff
    ;[s[i], s[j]] = [s[j], s[i]]
  }
  const out = Buffer.alloc(data.length)
  for (let n = 0, i = 0, j = 0; n < data.length; n++) {
    i = (i + 1) & 0xff
    j = (j + s[i]) & 0xff
    ;[s[i], s[j]] = [s[j], s[i]]
    out[n] = data[n] ^ s[(s[i] + s[j]) & 0xff]
  }
  return out
}

/** Each string's bytes in a PDF object's text, with where it is: literal or hex, not a dictionary's << >>. */
function strings(text) {
  const out = []
  for (let i = 0; i < text.length; ) {
    const c = text[i]
    if (c === '%') {
      while (i < text.length && text[i] !== '\n' && text[i] !== '\r') i++
    } else if (c === '(') {
      const start = i
      const bytes = []
      for (let depth = 0; i < text.length; i++) {
        const ch = text[i]
        if (ch === '\\') {
          const e = text[++i]
          const map = { n: 10, r: 13, t: 9, b: 8, f: 12 }
          if (e in map) bytes.push(map[e])
          else if (/[0-7]/.test(e)) {
            const oct = /^[0-7]{1,3}/.exec(text.slice(i))[0]
            bytes.push(parseInt(oct, 8) & 0xff)
            i += oct.length - 1
          } else bytes.push(e.charCodeAt(0))
          continue
        }
        if (ch === '(' && depth++ === 0) continue
        if (ch === ')' && --depth === 0) break
        bytes.push(ch.charCodeAt(0))
      }
      out.push({ start, end: ++i, bytes: Buffer.from(bytes) })
    } else if (c === '<' && text[i + 1] !== '<') {
      const start = i
      const end = text.indexOf('>', i) + 1
      out.push({ start, end, bytes: Buffer.from(text.slice(start + 1, end - 1).replace(/\s/g, ''), 'hex') })
      i = end
    } else i += c === '<' || c === '>' ? 2 : 1
  }
  return out
}

/**
 * A PDF from object bodies (object 1 is the catalog; a body may be [dictionary, stream data]),
 * encrypted with `security`: { r: 2, 3 or 4, aes, encryptMetadata, length }. `length: false`
 * leaves /Length out, as some writers do for AES-128. Returns the bytes and the trailer's /ID.
 */
export function encryptedPdf(objects, { r = 3, aes = false, encryptMetadata = true, length = true } = {}) {
  const id = randomBytes(16)
  const n = r === 2 ? 5 : 16
  const xorKey = (key, i) => key.map((b) => b ^ i)
  let h = md5(Buffer.concat([Buffer.from('owner'), PAD]).subarray(0, 32))
  if (r >= 3) for (let i = 0; i < 50; i++) h = md5(h)
  let o = rc4(h.subarray(0, n), PAD)
  if (r >= 3) for (let i = 1; i <= 19; i++) o = rc4(xorKey(h.subarray(0, n), i), o)
  const p = Buffer.alloc(4)
  p.writeInt32LE(-4)
  let key = md5(PAD, o, p, id, r >= 4 && !encryptMetadata ? Buffer.alloc(4, 0xff) : Buffer.alloc(0))
  if (r >= 3) for (let i = 0; i < 50; i++) key = md5(key.subarray(0, n))
  key = key.subarray(0, n)
  let u = rc4(key, PAD)
  if (r >= 3) {
    u = rc4(key, md5(PAD, id))
    for (let i = 1; i <= 19; i++) u = rc4(xorKey(key, i), u)
    u = Buffer.concat([u, Buffer.alloc(16)])
  }
  const crypt = (num, data) => {
    const k = md5(key, Buffer.from([num & 0xff, num >> 8, num >> 16, 0, 0]), aes ? Buffer.from('sAlT') : Buffer.alloc(0)).subarray(0, Math.min(n + 5, 16))
    if (!aes) return rc4(k, data)
    const iv = randomBytes(16)
    const c = createCipheriv('aes-128-cbc', k, iv)
    return Buffer.concat([iv, c.update(data), c.final()])
  }
  const lengthKey = length ? ` /Length ${n * 8}` : ''
  const filters = r === 4 ? `/CF << /StdCF << /CFM /${aes ? 'AESV2' : 'V2'}${lengthKey ? ' /Length 16' : ''} /AuthEvent /DocOpen >> >> /StmF /StdCF /StrF /StdCF${encryptMetadata ? '' : ' /EncryptMetadata false'}` : ''
  const encrypt = `<< /Filter /Standard /V ${r === 2 ? 1 : r === 3 ? 2 : 4} /R ${r}${lengthKey} /P -4 /O <${o.toString('hex')}> /U <${u.toString('hex')}> ${filters} >>`
  let out = '%PDF-1.7\n'
  const offsets = objects.map((body, i) => {
    const num = i + 1
    const [dict, data] = Array.isArray(body) ? body : [body]
    // Each string encrypted with its object's key, and written in hex.
    let text = ''
    let last = 0
    for (const s of strings(dict)) {
      text += dict.slice(last, s.start) + `<${crypt(num, s.bytes).toString('hex')}>`
      last = s.end
    }
    text += dict.slice(last)
    const at = out.length
    if (data === undefined) out += `${num} 0 obj\n${text}\nendobj\n`
    else {
      const body = crypt(num, Buffer.from(data, 'latin1')).toString('latin1')
      out += `${num} 0 obj\n${text.replace(/>>\s*$/, ` /Length ${body.length} >>`)}\nstream\n${body}\nendstream\nendobj\n`
    }
    return at
  })
  offsets.push(out.length)
  out += `${objects.length + 1} 0 obj\n${encrypt}\nendobj\n`
  const xref = out.length
  out += `xref\n0 ${offsets.length + 1}\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${offsets.length + 1} /Root 1 0 R /ID [<${id.toString('hex')}> <${id.toString('hex')}>] /Encrypt ${objects.length + 1} 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return { bytes: Uint8Array.from(out, (c) => c.charCodeAt(0)), id }
}
