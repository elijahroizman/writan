// The standard security handler of PDF (ISO 32000-2, 7.6.4): the file's key from the password the
// document was opened with, as a reader finds it, and how each object's strings and streams are
// encrypted with it. PDFium writes metadata streams without encryption (metadata.ts), and objects
// packed into an object stream lose their own encryption to the stream's (pack.ts).
//
// RC4, AES-128 and AES-256 run here, synchronously: a form has thousands of strings, and an await
// for each would take longer than the save. Only finding an AES-256 key uses WebCrypto, for SHA-2.

import { get, refOf, stringBytes, type Text } from './relink.ts'

type Bytes = Uint8Array<ArrayBuffer>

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
  const view = new DataView(out.buffer)
  ;[a0, b0, c0, d0].forEach((v, i) => view.setUint32(i * 4, v, true))
  return out
}

export function rc4(key: Uint8Array, data: Uint8Array): Bytes {
  const s = new Uint8Array(256)
  for (let i = 0; i < 256; i++) s[i] = i
  for (let i = 0, j = 0; i < 256; i++) {
    j = (j + s[i] + key[i % key.length]) & 0xff
    const t = s[i]
    s[i] = s[j]
    s[j] = t
  }
  const out = new Uint8Array(data.length)
  for (let n = 0, i = 0, j = 0; n < data.length; n++) {
    i = (i + 1) & 0xff
    j = (j + s[i]) & 0xff
    const t = s[i]
    s[i] = s[j]
    s[j] = t
    out[n] = data[n] ^ s[(s[i] + s[j]) & 0xff]
  }
  return out
}

// ── AES (FIPS 197), CBC with PKCS #7 padding as PDF uses it

const SBOX = new Uint8Array(256)
const INV = new Uint8Array(256)
/** Multiplication in GF(2^8). */
const mul = (a: number, b: number) => {
  let p = 0
  for (let i = 0; i < 8; i++) {
    if (b & 1) p ^= a
    const hi = a & 0x80
    a = (a << 1) & 0xff
    if (hi) a ^= 0x1b
    b >>= 1
  }
  return p
}
{
  // The S-box from multiplicative inverses (by powers of 3, which reach every other byte) and the affine map.
  const exp = new Uint8Array(256)
  const log = new Uint8Array(256)
  for (let i = 0, x = 1; i < 255; i++, x = mul(x, 3)) {
    exp[i] = x
    log[x] = i
  }
  for (let x = 0; x < 256; x++) {
    const inv = x ? exp[(255 - log[x]) % 255] : 0
    let s = inv
    for (let r = 1; r < 5; r++) s ^= ((inv << r) | (inv >> (8 - r))) & 0xff
    SBOX[x] = s ^ 0x63
    INV[s ^ 0x63] = x
  }
}
/** Round tables: each S-box output times the MixColumns columns, for encrypting and decrypting. */
const TE = new Uint32Array(256)
const TD = new Uint32Array(256)
for (let x = 0; x < 256; x++) {
  const s = SBOX[x]
  TE[x] = ((mul(s, 2) << 24) | (s << 16) | (s << 8) | mul(s, 3)) >>> 0
  const v = INV[x]
  TD[x] = ((mul(v, 14) << 24) | (mul(v, 9) << 16) | (mul(v, 13) << 8) | mul(v, 11)) >>> 0
}
const rot = (w: number, n: number) => ((w >>> n) | (w << (32 - n))) >>> 0

interface AesKey {
  enc: Uint32Array
  dec: Uint32Array
  rounds: number
}

function expand(key: Uint8Array): AesKey {
  const nk = key.length / 4
  const rounds = nk + 6
  const enc = new Uint32Array(4 * (rounds + 1))
  for (let i = 0; i < nk; i++) enc[i] = ((key[4 * i] << 24) | (key[4 * i + 1] << 16) | (key[4 * i + 2] << 8) | key[4 * i + 3]) >>> 0
  let rcon = 1
  for (let i = nk; i < enc.length; i++) {
    let t = enc[i - 1]
    if (i % nk === 0) {
      t = ((SBOX[(t >>> 16) & 0xff] << 24) | (SBOX[(t >>> 8) & 0xff] << 16) | (SBOX[t & 0xff] << 8) | SBOX[t >>> 24]) ^ (rcon << 24)
      rcon = mul(rcon, 2)
    } else if (nk > 6 && i % nk === 4) t = (SBOX[t >>> 24] << 24) | (SBOX[(t >>> 16) & 0xff] << 16) | (SBOX[(t >>> 8) & 0xff] << 8) | SBOX[t & 0xff]
    enc[i] = (enc[i - nk] ^ t) >>> 0
  }
  // The equivalent inverse cipher's round keys: reversed, InvMixColumns on the middle ones.
  const dec = new Uint32Array(enc.length)
  for (let r = 0; r <= rounds; r++) {
    for (let c = 0; c < 4; c++) {
      const w = enc[4 * (rounds - r) + c]
      dec[4 * r + c] = r === 0 || r === rounds ? w : (TD[SBOX[w >>> 24]] ^ rot(TD[SBOX[(w >>> 16) & 0xff]], 8) ^ rot(TD[SBOX[(w >>> 8) & 0xff]], 16) ^ rot(TD[SBOX[w & 0xff]], 24)) >>> 0
    }
  }
  return { enc, dec, rounds }
}

/** One 16-byte block, in place in `s` (four big-endian words). */
function block(k: AesKey, s: Uint32Array, decrypt: boolean) {
  const w = decrypt ? k.dec : k.enc
  const t = decrypt ? TD : TE
  const box = decrypt ? INV : SBOX
  // Decrypting reads the columns the other way round.
  const [o1, o2, o3] = decrypt ? [3, 2, 1] : [1, 2, 3]
  let [a, b, c, d] = [s[0] ^ w[0], s[1] ^ w[1], s[2] ^ w[2], s[3] ^ w[3]]
  for (let r = 1; r < k.rounds; r++) {
    const x = [a, b, c, d]
    const col = (i: number) => (t[x[i] >>> 24] ^ rot(t[(x[(i + o1) % 4] >>> 16) & 0xff], 8) ^ rot(t[(x[(i + o2) % 4] >>> 8) & 0xff], 16) ^ rot(t[x[(i + o3) % 4] & 0xff], 24) ^ w[4 * r + i]) >>> 0
    ;[a, b, c, d] = [col(0), col(1), col(2), col(3)]
  }
  const x = [a, b, c, d]
  const r = 4 * k.rounds
  for (let i = 0; i < 4; i++) {
    s[i] = (((box[x[i] >>> 24] << 24) | (box[(x[(i + o1) % 4] >>> 16) & 0xff] << 16) | (box[(x[(i + o2) % 4] >>> 8) & 0xff] << 8) | box[x[(i + o3) % 4] & 0xff]) ^ w[r + i]) >>> 0
  }
}

const words = new Uint32Array(4)
const load = (b: Uint8Array, at: number) => {
  for (let i = 0; i < 4; i++) words[i] = ((b[at + 4 * i] << 24) | (b[at + 4 * i + 1] << 16) | (b[at + 4 * i + 2] << 8) | b[at + 4 * i + 3]) >>> 0
}
const store = (b: Uint8Array, at: number) => {
  for (let i = 0; i < 4; i++) {
    b[at + 4 * i] = words[i] >>> 24
    b[at + 4 * i + 1] = (words[i] >>> 16) & 0xff
    b[at + 4 * i + 2] = (words[i] >>> 8) & 0xff
    b[at + 4 * i + 3] = words[i] & 0xff
  }
}

/** AES-CBC of whole blocks, without padding. */
export function aesCbc(key: Uint8Array, iv: Uint8Array, data: Uint8Array, decrypt: boolean): Bytes {
  const k = expand(key)
  const out = new Uint8Array(data.length)
  const chain = Uint8Array.from(iv)
  for (let at = 0; at + 16 <= data.length; at += 16) {
    if (decrypt) {
      load(data, at)
      block(k, words, true)
      store(out, at)
      for (let i = 0; i < 16; i++) out[at + i] ^= chain[i]
      chain.set(data.subarray(at, at + 16))
    } else {
      for (let i = 0; i < 16; i++) out[at + i] = data[at + i] ^ chain[i]
      load(out, at)
      block(k, words, false)
      store(out, at)
      chain.set(out.subarray(at, at + 16))
    }
  }
  return out
}

/** AES-CBC as PDF writes it: a random IV first, then the data padded to whole blocks. */
function aesEncrypt(key: Uint8Array, data: Uint8Array): Bytes {
  const iv = crypto.getRandomValues(new Uint8Array(16))
  const n = 16 - (data.length % 16)
  const padded = new Uint8Array(data.length + n)
  padded.set(data)
  padded.fill(n, data.length)
  return join(iv, aesCbc(key, iv, padded, false))
}

/** What aesEncrypt wrote, or null when it can't be: too short, or its padding is wrong. */
function aesDecrypt(key: Uint8Array, data: Uint8Array): Bytes | null {
  if (data.length < 32 || data.length % 16) return data.length === 16 ? new Uint8Array() : null
  const out = aesCbc(key, data.subarray(0, 16), data.subarray(16), true)
  const n = out[out.length - 1]
  if (n < 1 || n > 16 || out.subarray(out.length - n).some((b) => b !== n)) return null
  return out.slice(0, out.length - n)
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
    const e = aesCbc(k.subarray(0, 16), k.subarray(16, 32), k1, false)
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
  const zero = new Uint8Array(16)
  if (same(await hash(revision, pw, o.subarray(32, 40), u.subarray(0, 48)), o, 32)) {
    return aesCbc(await hash(revision, pw, o.subarray(40, 48), u.subarray(0, 48)), zero, oe.subarray(0, 32), true)
  }
  if (same(await hash(revision, pw, u.subarray(32, 40), new Uint8Array()), u, 32)) {
    return aesCbc(await hash(revision, pw, u.subarray(40, 48), new Uint8Array()), zero, ue.subarray(0, 32), true)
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

type Method = 'RC4' | 'AES128' | 'AES256' | 'none'

/** How one object's strings or streams are encrypted. Each returns null for data it can't decrypt. */
export interface Security {
  /** Encrypt or decrypt a stream's data as object `num` `gen` holds it. */
  encryptStream(num: number, gen: number, data: Uint8Array): Bytes
  decryptStream(num: number, gen: number, data: Uint8Array): Bytes | null
  /** The same for a string in the object. */
  encryptString(num: number, gen: number, data: Uint8Array): Bytes
  decryptString(num: number, gen: number, data: Uint8Array): Bytes | null
  /** Whether the document's own metadata stream is encrypted too. */
  metadata: boolean
}

/** The first string of a trailer's /ID, as bytes. */
export function firstId(trailer: Text): Bytes | null {
  const ids = get(trailer, 'ID')
  const at = ids?.mask.startsWith('[') ? ids.mask.indexOf('(') : -1
  return at < 0 ? null : stringBytes(ids!.text.slice(at, ids!.mask.indexOf(')', at) + 1))
}

/**
 * The last file's answer: the steps of a save each ask about the same file, and an AES-256 key
 * takes 64 rounds of SHA-2 to find. One file at a time; the worker forgets it when another opens.
 */
let last: { key: string; security: Promise<Security | null> } | null = null

export function forgetSecurity() {
  last = null
}

/**
 * How a file whose trailer is `trailer` and whose /Encrypt dictionary is `dict` is encrypted,
 * opened with `password` (the user's or the owner's). Null when it uses another handler or the
 * password doesn't open it.
 */
export function security(trailer: Text, dict: Text, password: string): Promise<Security | null> {
  const key = `${dict.text}\0${get(trailer, 'ID')?.text ?? ''}\0${password}`
  if (last?.key !== key) last = { key, security: findSecurity(trailer, dict, password) }
  return last.security
}

async function findSecurity(trailer: Text, dict: Text, password: string): Promise<Security | null> {
  const name = (key: string, d = dict) => get(d, key)?.mask.trim()
  const number = (key: string, d = dict) => Number(name(key, d))
  const bytes = (key: string) => {
    const v = get(dict, key)
    return (v && stringBytes(v.text.trim())) ?? new Uint8Array()
  }
  if (name('Filter') !== '/Standard') return null
  const [v, revision] = [number('V'), number('R')]
  const metadata = name('EncryptMetadata') !== 'false'
  if (refOf(get(dict, 'CF')) || refOf(get(dict, 'O')) || refOf(get(dict, 'U'))) return null
  // Which method strings and streams use: the crypt filters /StrF and /StmF name, from version 4 on.
  let cfLength = 0
  const methodOf = (key: 'StrF' | 'StmF'): Method | '' => {
    if (v === 1 || v === 2) return 'RC4'
    if (v !== 4 && v !== 5) return ''
    const filter = name(key) ?? '/Identity'
    if (filter === '/Identity') return 'none'
    const filters = get(dict, 'CF')
    const own = filters?.mask.startsWith('<<') ? get(filters, filter.slice(1)) : undefined
    if (!own?.mask.startsWith('<<')) return ''
    const cfm = name('CFM', own)
    if (cfm === '/V2' && get(own, 'Length')) cfLength = number('Length', own)
    return cfm === '/V2' ? 'RC4' : cfm === '/AESV2' ? 'AES128' : cfm === '/AESV3' ? 'AES256' : cfm === '/None' ? 'none' : ''
  }
  const strings = methodOf('StrF')
  const streams = methodOf('StmF')
  if (!strings || !streams) return null
  const [o, u] = [bytes('O'), bytes('U')]

  let key: Bytes | null
  let length: number
  if (strings === 'AES256' || streams === 'AES256') {
    if (v !== 5 || (revision !== 5 && revision !== 6)) return null
    key = await keyV5(revision, password, o, u, bytes('OE'), bytes('UE'))
    length = 32
  } else {
    if (revision < 2 || revision > 4) return null
    const id = firstId(trailer)
    if (!id?.length) return null
    // The key's length in bytes. AES-128 is always 16, whatever /Length says or leaves out. A
    // crypt filter's RC4 /Length is in bits, or in bytes as some writers put it.
    const bits = cfLength || number('Length') || (v >= 4 ? 128 : 40)
    length = revision === 2 ? 5 : strings === 'AES128' || streams === 'AES128' ? 16 : bits <= 16 ? bits : bits / 8
    if (!Number.isInteger(length) || length < 5 || length > 16) return null
    const p = number('P')
    key = keyV4(revision, length, latin1(password), o, p, id, metadata)
    if (!opensUser(revision, key, u, id)) {
      key = keyV4(revision, length, userFromOwner(revision, length, latin1(password), o), o, p, id, metadata)
      if (!opensUser(revision, key, u, id)) return null
    }
  }
  if (!key) return null
  const fileKey = key

  /** The key for one object: the file's own for AES-256, else from it and the object's number. */
  const objectKey = (method: Method, num: number, gen: number) =>
    method === 'AES256'
      ? fileKey
      : md5(join(fileKey, [num & 0xff, (num >> 8) & 0xff, (num >> 16) & 0xff, gen & 0xff, (gen >> 8) & 0xff], method === 'AES128' ? [0x73, 0x41, 0x6c, 0x54] : [])).subarray(0, Math.min(length + 5, 16))
  const encrypt = (method: Method) => (num: number, gen: number, data: Uint8Array): Bytes =>
    method === 'none' ? Uint8Array.from(data) : method === 'RC4' ? rc4(objectKey(method, num, gen), data) : aesEncrypt(objectKey(method, num, gen), data)
  const decrypt = (method: Method) => (num: number, gen: number, data: Uint8Array): Bytes | null =>
    method === 'none' ? Uint8Array.from(data) : method === 'RC4' ? rc4(objectKey(method, num, gen), data) : aesDecrypt(objectKey(method, num, gen), data)
  return {
    encryptStream: encrypt(streams),
    decryptStream: decrypt(streams),
    encryptString: encrypt(strings),
    decryptString: decrypt(strings),
    metadata,
  }
}
