// The standard security handler of PDF (ISO 32000-2, 7.6.4), only as far as encrypting a stream
// of a file PDFium saved: PDFium writes metadata streams without encryption (metadata.ts). The
// file's key comes from the password the document was opened with, as a reader finds it.

import { get, refOf, stringBytes } from './relink.ts'

type Bytes = Uint8Array<ArrayBuffer>

/** Encrypts one stream's data the way a reader of the file decrypts it, or decrypts it. */
export type StreamCipher = (num: number, gen: number, data: Bytes) => Promise<Bytes>

const PAD = Uint8Array.from([
  0x28, 0xbf, 0x4e, 0x5e, 0x4e, 0x75, 0x8a, 0x41, 0x64, 0x00, 0x4e, 0x56, 0xff, 0xfa, 0x01, 0x08,
  0x2e, 0x2e, 0x00, 0xb6, 0xd0, 0x68, 0x3e, 0x80, 0x2f, 0x0c, 0xa9, 0xfe, 0x64, 0x53, 0x69, 0x7a,
])

const join = (...parts: ArrayLike<number>[]): Bytes => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  let at = 0
  for (const p of parts) {
    out.set(p, at)
    at += p.length
  }
  return out
}
const same = (a: Uint8Array, b: Uint8Array, n: number) => a.length >= n && b.length >= n && a.subarray(0, n).every((v, i) => v === b[i])

// ── MD5 (RFC 1321), which WebCrypto doesn't have

const S = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21]
const K = Array.from({ length: 64 }, (_, i) => Math.floor(Math.abs(Math.sin(i + 1)) * 2 ** 32) >>> 0)

export function md5(data: Uint8Array): Bytes {
  const length = data.length
  const blocks = ((length + 8) >> 6) + 1
  const words = new Uint32Array(blocks * 16)
  for (let i = 0; i < length; i++) words[i >> 2] |= data[i] << ((i % 4) * 8)
  words[length >> 2] |= 0x80 << ((length % 4) * 8)
  words[blocks * 16 - 2] = (length * 8) >>> 0
  words[blocks * 16 - 1] = Math.floor(length / 0x20000000)
  let [a0, b0, c0, d0] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476]
  for (let block = 0; block < blocks; block++) {
    let [a, b, c, d] = [a0, b0, c0, d0]
    for (let i = 0; i < 64; i++) {
      let f: number
      let g: number
      if (i < 16) [f, g] = [(b & c) | (~b & d), i]
      else if (i < 32) [f, g] = [(d & b) | (~d & c), (5 * i + 1) % 16]
      else if (i < 48) [f, g] = [b ^ c ^ d, (3 * i + 5) % 16]
      else [f, g] = [c ^ (b | ~d), (7 * i) % 16]
      const sum = (a + f + K[i] + words[block * 16 + g]) | 0
      const s = S[(i >> 4) * 4 + (i % 4)]
      ;[a, d, c] = [d, c, b]
      b = (b + ((sum << s) | (sum >>> (32 - s)))) | 0
    }
    a0 = (a0 + a) | 0
    b0 = (b0 + b) | 0
    c0 = (c0 + c) | 0
    d0 = (d0 + d) | 0
  }
  const out = new Uint8Array(16)
  new DataView(out.buffer).setUint32(0, a0, true)
  new DataView(out.buffer).setUint32(4, b0, true)
  new DataView(out.buffer).setUint32(8, c0, true)
  new DataView(out.buffer).setUint32(12, d0, true)
  return out
}

export function rc4(key: Uint8Array, data: Uint8Array): Bytes {
  const s = Uint8Array.from({ length: 256 }, (_, i) => i)
  for (let i = 0, j = 0; i < 256; i++) {
    j = (j + s[i] + key[i % key.length]) & 0xff
    ;[s[i], s[j]] = [s[j], s[i]]
  }
  const out = new Uint8Array(data.length)
  for (let n = 0, i = 0, j = 0; n < data.length; n++) {
    i = (i + 1) & 0xff
    j = (j + s[i]) & 0xff
    ;[s[i], s[j]] = [s[j], s[i]]
    out[n] = data[n] ^ s[(s[i] + s[j]) & 0xff]
  }
  return out
}

const aesKey = (key: Uint8Array, use: KeyUsage) => crypto.subtle.importKey('raw', key as Bytes, 'AES-CBC', false, [use])

/** AES-CBC with the padding PDF streams use, the IV first. */
async function aesEncrypt(key: Uint8Array, data: Bytes): Promise<Bytes> {
  const iv = crypto.getRandomValues(new Uint8Array(16))
  return join(iv, new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-CBC', iv }, await aesKey(key, 'encrypt'), data)))
}

/** The other way around. */
async function aesDecrypt(key: Uint8Array, data: Bytes): Promise<Bytes> {
  const iv = data.subarray(0, 16)
  return new Uint8Array(await crypto.subtle.decrypt({ name: 'AES-CBC', iv }, await aesKey(key, 'decrypt'), data.subarray(16)))
}

/** AES-CBC of whole blocks without padding: WebCrypto adds a block of it, which goes. */
async function aesEncryptBlocks(key: Uint8Array, iv: Uint8Array, data: Bytes): Promise<Bytes> {
  const out = new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-CBC', iv: iv as Bytes }, await aesKey(key, 'encrypt'), data))
  return out.subarray(0, data.length)
}

/** AES-256-CBC decryption of whole blocks without padding, with a zero IV. WebCrypto checks for
 *  padding, so a block of it is made to follow: its encryption chained on the last block. */
async function aesDecryptBlocks(key: Uint8Array, data: Bytes): Promise<Bytes> {
  const last = data.subarray(data.length - 16)
  const tail = await aesEncryptBlocks(key, last, new Uint8Array(16).fill(16))
  const out = await crypto.subtle.decrypt({ name: 'AES-CBC', iv: new Uint8Array(16) }, await aesKey(key, 'decrypt'), join(data, tail))
  return new Uint8Array(out)
}

const sha = async (bits: 256 | 384 | 512, data: Bytes) => new Uint8Array(await crypto.subtle.digest(`SHA-${bits}`, data))

/** Algorithm 2.B (revision 6), or plain SHA-256 for revision 5. */
async function hash(revision: number, password: Uint8Array, salt: Uint8Array, user: Uint8Array): Promise<Bytes> {
  let k = await sha(256, join(password, salt, user))
  if (revision < 6) return k
  for (let round = 0; ; round++) {
    const one = join(password, k, user)
    const k1 = new Uint8Array(one.length * 64)
    for (let i = 0; i < 64; i++) k1.set(one, i * one.length)
    const e = await aesEncryptBlocks(k.subarray(0, 16), k.subarray(16, 32), k1)
    let sum = 0
    for (let i = 0; i < 16; i++) sum += e[i]
    k = await sha(([256, 384, 512] as const)[sum % 3], e)
    if (round >= 63 && e[e.length - 1] <= round - 31) return k.subarray(0, 32)
  }
}

/** Algorithm 2.A: the key of an AES-256 file, from its user or owner password. */
async function keyV5(revision: number, password: string, o: Uint8Array, u: Uint8Array, oe: Uint8Array, ue: Uint8Array): Promise<Bytes | null> {
  if (o.length < 48 || u.length < 48 || oe.length < 32 || ue.length < 32) return null
  const pw = new TextEncoder().encode(password.normalize('NFKC')).subarray(0, 127)
  if (same(await hash(revision, pw, o.subarray(32, 40), u.subarray(0, 48)), o, 32)) {
    return aesDecryptBlocks(await hash(revision, pw, o.subarray(40, 48), u.subarray(0, 48)), oe.slice(0, 32))
  }
  if (same(await hash(revision, pw, u.subarray(32, 40), new Uint8Array()), u, 32)) {
    return aesDecryptBlocks(await hash(revision, pw, u.subarray(40, 48), new Uint8Array()), ue.slice(0, 32))
  }
  return null
}

/** A password as revisions 2 to 4 take it: its first 32 bytes, padded with PAD. */
const padded = (password: Uint8Array) => join(password.subarray(0, 32), PAD.subarray(0, Math.max(0, 32 - password.length)))
const latin1 = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0) & 0xff)

/** Algorithm 2: the key from a user password. */
function keyV4(revision: number, length: number, user: Uint8Array, o: Uint8Array, p: number, id: Uint8Array, metadata: boolean): Bytes {
  const permissions = new Uint8Array(4)
  new DataView(permissions.buffer).setInt32(0, p, true)
  let h = md5(join(padded(user), o.subarray(0, 32), permissions, id, revision >= 4 && !metadata ? [0xff, 0xff, 0xff, 0xff] : []))
  if (revision >= 3) for (let i = 0; i < 50; i++) h = md5(h.subarray(0, length))
  return h.slice(0, length)
}

/** Algorithms 4 and 5: whether a key is the one the user password gives. */
function opensUser(revision: number, key: Uint8Array, u: Uint8Array, id: Uint8Array): boolean {
  if (revision < 3) return same(rc4(key, PAD), u, 32)
  let x = rc4(key, md5(join(PAD, id)))
  for (let i = 1; i <= 19; i++) x = rc4(key.map((b) => b ^ i), x)
  return same(x, u, 16)
}

/** Algorithm 7: the user password from the owner password. */
function userFromOwner(revision: number, length: number, owner: Uint8Array, o: Uint8Array): Bytes {
  let h = md5(padded(owner))
  if (revision >= 3) for (let i = 0; i < 50; i++) h = md5(h)
  const key = h.subarray(0, length)
  if (revision < 3) return rc4(key, o.subarray(0, 32))
  let x: Bytes = o.slice(0, 32)
  for (let i = 19; i >= 0; i--) x = rc4(key.map((b) => b ^ i), x)
  return x
}

type Text = Parameters<typeof get>[0]

/**
 * How to encrypt and decrypt the streams (and strings) of a file whose trailer is `trailer` and whose /Encrypt dictionary is
 * `dict`, opened with `password`. Null when the file uses another handler, the password doesn't
 * open it, or its streams aren't encrypted. `metadata`: whether the document's own metadata stream
 * is encrypted too.
 */
export async function streamCipher(trailer: Text, dict: Text, password: string): Promise<{ cipher: StreamCipher; decipher: StreamCipher; metadata: boolean } | null> {
  const name = (key: string, d = dict) => get(d, key)?.mask.trim()
  const number = (key: string) => Number(name(key))
  const bytes = (key: string) => {
    const v = get(dict, key)
    return (v && stringBytes(v.text.trim())) ?? new Uint8Array()
  }
  if (name('Filter') !== '/Standard') return null
  const [v, revision] = [number('V'), number('R')]
  const metadata = name('EncryptMetadata') !== 'false'
  // Which method streams use: the crypt filter /StmF names, from version 4 on.
  let method = v === 1 || v === 2 ? 'RC4' : ''
  if (v === 4 || v === 5) {
    const filter = name('StmF') ?? '/Identity'
    if (filter === '/Identity') return null
    const filters = get(dict, 'CF')
    const own = filters?.mask.startsWith('<<') ? get(filters, filter.slice(1)) : undefined
    const cfm = own?.mask.startsWith('<<') ? name('CFM', own) : undefined
    method = cfm === '/V2' ? 'RC4' : cfm === '/AESV2' ? 'AES128' : cfm === '/AESV3' ? 'AES256' : ''
  }
  if (!method || refOf(get(dict, 'CF')) || refOf(get(dict, 'O')) || refOf(get(dict, 'U'))) return null
  const [o, u] = [bytes('O'), bytes('U')]

  if (method === 'AES256') {
    if (v !== 5 || (revision !== 5 && revision !== 6)) return null
    const key = await keyV5(revision, password, o, u, bytes('OE'), bytes('UE'))
    return key && { cipher: (_num, _gen, data) => aesEncrypt(key, data), decipher: (_num, _gen, data) => aesDecrypt(key, data), metadata }
  }

  if (revision < 2 || revision > 4) return null
  // The first string of the trailer's /ID.
  const ids = get(trailer, 'ID')
  const at = ids?.mask.startsWith('[') ? ids.mask.indexOf('(') : -1
  const id = at < 0 ? null : stringBytes(ids!.text.slice(at, ids!.mask.indexOf(')', at) + 1))
  if (!id?.length) return null
  const length = revision === 2 ? 5 : (number('Length') || 40) / 8
  if (!Number.isInteger(length) || length < 5 || length > 16) return null
  const p = number('P')
  let key = keyV4(revision, length, latin1(password), o, p, id, metadata)
  if (!opensUser(revision, key, u, id)) {
    key = keyV4(revision, length, userFromOwner(revision, length, latin1(password), o), o, p, id, metadata)
    if (!opensUser(revision, key, u, id)) return null
  }
  const aes = method === 'AES128'
  const objectKey = (num: number, gen: number) => {
    const salt = aes ? [0x73, 0x41, 0x6c, 0x54] : []
    return md5(join(key, [num & 0xff, (num >> 8) & 0xff, (num >> 16) & 0xff, gen & 0xff, (gen >> 8) & 0xff], salt)).subarray(0, Math.min(length + 5, 16))
  }
  return {
    cipher: async (num, gen, data) => (aes ? aesEncrypt(objectKey(num, gen), data) : rc4(objectKey(num, gen), data)),
    decipher: async (num, gen, data) => (aes ? aesDecrypt(objectKey(num, gen), data) : rc4(objectKey(num, gen), data)),
    metadata,
  }
}
