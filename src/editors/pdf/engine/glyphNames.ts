// The letters behind the glyph names in a simple font's /Differences, and behind the codes of the
// encodings it can start from.

const NAMED: Record<string, number> = Object.fromEntries(
  (
    'hamza 621 alefmaddaabove 622 alefhamzaabove 623 wawhamzaabove 624 alefhamzabelow 625 yehhamzaabove 626 alef 627 beh 628 tehmarbuta 629 teh 62a theh 62b ' +
    'jeem 62c hah 62d khah 62e dal 62f thal 630 reh 631 zain 632 seen 633 sheen 634 sad 635 dad 636 tah 637 zah 638 ain 639 ghain 63a tatweel 640 kashidaautonosidebearing 640 ' +
    'feh 641 qaf 642 kaf 643 lam 644 meem 645 noon 646 heh 647 waw 648 alefmaksura 649 yeh 64a fathatan 64b dammatan 64c kasratan 64d fatha 64e damma 64f kasra 650 shadda 651 sukun 652 ' +
    'peh 67e tteh 679 tcheh 686 ddal 688 rreh 691 jeh 698 veh 6a4 gaf 6af noonghunna 6ba yehbarree 6d2 comma 60c semicolon 61b question 61f'
  )
    .split(/ (?=[a-z])/)
    .map((pair) => pair.split(' '))
    .map(([name, code]) => [name, parseInt(code, 16)]),
)
/** Adobe's numbers for Cyrillic, Arabic and Hebrew: where each run of them starts, its first letter, and how long it is. */
const AFII: [number, number, number][] = [
  [10017, 0x410, 6], [10023, 0x401, 1], [10024, 0x416, 26], [10050, 0x490, 1], [10051, 0x402, 11], [10062, 0x40e, 1], [10065, 0x430, 6], [10071, 0x451, 1],
  [10072, 0x436, 26], [10098, 0x491, 1], [10099, 0x452, 11], [10110, 0x45e, 1], [10145, 0x40f, 1], [10193, 0x45f, 1], [57664, 0x5d0, 27],
  [57381, 0x66a, 1], [57388, 0x60c, 1], [57392, 0x660, 10], [57403, 0x61b, 1], [57407, 0x61f, 1], [57409, 0x621, 26], [57440, 0x640, 7], [57448, 0x648, 11],
  [57470, 0x647, 1], [57505, 0x6a4, 1], [57506, 0x67e, 1], [57507, 0x686, 1], [57508, 0x698, 1], [57509, 0x6af, 1], [57511, 0x679, 1], [57512, 0x688, 1],
  [57513, 0x691, 1], [57514, 0x6ba, 1], [57519, 0x6d2, 1], [57534, 0x6d5, 1],
]

const names = (list: string, first: number) => list.split(' ').map((name, i) => [name, String.fromCharCode(first + i)] as const)
/** The names of punctuation, symbols and letters that aren't their own name. */
const SIGNS = new Map<string, string>([
  ...names('space exclam quotedbl numbersign dollar percent ampersand quotesingle parenleft parenright asterisk plus comma hyphen period slash zero one two three four five six seven eight nine colon semicolon less equal greater question at', 32),
  ...names('bracketleft backslash bracketright asciicircum underscore grave', 91),
  ...names('braceleft bar braceright asciitilde', 123),
  ...names('nbspace exclamdown cent sterling currency yen brokenbar section dieresis copyright ordfeminine guillemotleft logicalnot sfthyphen registered macron degree plusminus twosuperior threesuperior acute mu paragraph periodcentered cedilla onesuperior ordmasculine guillemotright onequarter onehalf threequarters questiondown', 160),
  ...'AE\u00c6 ae\u00e6 Eth\u00d0 eth\u00f0 Oslash\u00d8 oslash\u00f8 Thorn\u00de thorn\u00fe germandbls\u00df multiply\u00d7 divide\u00f7 dotlessi\u0131 Lslash\u0141 lslash\u0142 OE\u0152 oe\u0153 Dcroat\u0110 dcroat\u0111 florin\u0192 circumflex\u02c6 tilde\u02dc breve\u02d8 dotaccent\u02d9 ring\u02da ogonek\u02db hungarumlaut\u02dd caron\u02c7 endash\u2013 emdash\u2014 quoteleft\u2018 quoteright\u2019 quotesinglbase\u201a quotedblleft\u201c quotedblright\u201d quotedblbase\u201e dagger\u2020 daggerdbl\u2021 bullet\u2022 ellipsis\u2026 perthousand\u2030 guilsinglleft\u2039 guilsinglright\u203a fraction\u2044 Euro\u20ac trademark\u2122 minus\u2212 fi\ufb01 fl\ufb02 middot\u00b7 overscore\u00af softhyphen\u00ad nonbreakingspace\u00a0 theta1\u03d1 Upsilon1\u03d2 phi1\u03d5 omega1\u03d6 Omega\u2126 partialdiff\u2202 Delta\u2206 product\u220f summation\u2211 radical\u221a infinity\u221e integral\u222b approxequal\u2248 notequal\u2260 lessequal\u2264 greaterequal\u2265 lozenge\u25ca pi\u03c0'
    .split(' ')
    .map((pair) => [pair.slice(0, -1), pair.slice(-1)] as const),
])
/** Greek letters by name, from U+0391 and U+03B1. The one after Rho is only a small letter. */
const GREEK = new Map(
  'Alpha Beta Gamma Delta Epsilon Zeta Eta Theta Iota Kappa Lambda Mu Nu Xi Omicron Pi Rho sigma1 Sigma Tau Upsilon Phi Chi Psi Omega'.split(' ').flatMap((name, i) => {
    const small = [name.toLowerCase(), String.fromCharCode(0x3b1 + i)] as const
    return name === small[0] ? [small] : [[name, String.fromCharCode(0x391 + i)] as const, small]
  }),
)
/** Accents by name, as the mark that joins the letter before it: Ccaron, eacute. */
const ACCENTS: Record<string, string> = { grave: '\u0300', acute: '\u0301', circumflex: '\u0302', tilde: '\u0303', macron: '\u0304', breve: '\u0306', dotaccent: '\u0307', dieresis: '\u0308', ring: '\u030a', hungarumlaut: '\u030b', caron: '\u030c', commaaccent: '\u0327', cedilla: '\u0327', ogonek: '\u0328', dieresistonos: '\u0308\u0301', tonos: '\u0301' }

/** The letters a font's codes stand for in `encoding` (the name of one, or none for the standard one), where /Differences doesn't say. */
export function encodedLetters(encoding: string): Map<number, string> {
  const out = new Map<number, string>()
  for (let code = 32; code < 127; code++) out.set(code, String.fromCharCode(code))
  if (encoding === 'WinAnsiEncoding' || encoding === 'MacRomanEncoding') {
    const upper = new TextDecoder(encoding === 'WinAnsiEncoding' ? 'windows-1252' : 'macintosh').decode(Uint8Array.from({ length: 128 }, (_, i) => 128 + i))
    // Codes with nothing to show, and those Windows left empty, which PDF makes bullets.
    // MacRoman's last one, Apple's logo, isn't in other fonts.
    ;[...upper].forEach((c, i) => c !== '\uf8ff' && out.set(128 + i, c < '\xa0' ? '\u2022' : c === '\xa0' ? ' ' : c === '\xad' ? '-' : c))
    return out
  }
  out.set(0x27, '\u2019').set(0x60, '\u2018')
  const put = (from: number, letters: string) => [...letters].forEach((c, i) => c !== '.' && out.set(from + i, c))
  put(0xa1, '\u00a1\u00a2\u00a3\u2044\u00a5\u0192\u00a7\u00a4\u0027\u201c\u00ab\u2039\u203a\ufb01\ufb02.\u2013\u2020\u2021\u00b7.\u00b6\u2022\u201a\u201e\u201d\u00bb\u2026\u2030.\u00bf')
  put(0xc1, '`\u00b4\u02c6\u02dc\u00af\u02d8\u02d9\u00a8.\u02da\u00b8.\u02dd\u02db\u02c7\u2014')
  // PDFium draws the codes it leaves empty as Latin-1.
  put(0xe1, '\u00c6.\u00aa....\u0141\u00d8\u0152\u00ba.....\u00e6...\u0131..\u0142\u00f8\u0153\u00df')
  for (let code = 0xa1; code < 256; code++) if (!out.has(code)) out.set(code, String.fromCharCode(code))
  return out
}

/** What a glyph's name stands for, in Arabic or in the Latin alphabet, or what `uni…` names of any script do. '' for another name. */
export function letterOf(glyph: string): string {
  // What follows a dot is only which shape it is: uni0645.init.
  const name = glyph.split('.')[0]
  const uni = /^uni((?:[0-9A-F]{4})+)$|^u([0-9A-F]{4,6})$/.exec(name)
  if (uni) return uni[2] ? String.fromCodePoint(Math.min(0x10ffff, parseInt(uni[2], 16))) : uni[1].match(/.{4}/g)!.map((h) => String.fromCharCode(parseInt(h, 16))).join('')
  const afii = /^afii(\d{5})$/.exec(name)
  if (afii) {
    const run = AFII.find(([from, , count]) => +afii[1] >= from && +afii[1] < from + count)
    return run ? String.fromCharCode(run[1] + +afii[1] - run[0]) : ''
  }
  if (/^[A-Za-z]$/.test(name)) return name
  // As letters: few fonts have these joined.
  if (/^ff[il]?$/.test(name)) return name
  const sign = SIGNS.get(name) ?? GREEK.get(name)
  if (sign) return sign === '\xa0' ? ' ' : sign === '\xad' ? '-' : sign
  for (const [accent, mark] of Object.entries(ACCENTS)) {
    const letter = name.endsWith(accent) ? name.slice(0, -accent.length) : ''
    if (/^[A-Za-z]$/.test(letter)) return (letter + mark).normalize('NFC')
    // omegatonos. Greek names that are also a sign's (Omega, the ohm) are the letter here.
    if (GREEK.has(letter)) return (GREEK.get(letter)! + mark).normalize('NFC')
  }
  const arabic = /^(.+?)(?:isolated|initial|medial|final)?arabic$/.exec(name)?.[1] ?? ''
  if (Object.hasOwn(NAMED, arabic)) return String.fromCharCode(NAMED[arabic])
  // "lamalefisolatedarabic" is two letters.
  const second = arabic.startsWith('lam') && NAMED[arabic.slice(3)]
  return second ? `\u0644${String.fromCharCode(second)}` : ''
}
