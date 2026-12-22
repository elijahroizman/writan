// The letters behind the glyph names a simple font's /Differences uses for Arabic. The rest of the
// names a font can use are in fontScan.ts, or say their letter themselves (uni0645).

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
/** Adobe's numbers for Arabic, afii57381 to afii57534: where each run of them starts, and its first letter. */
const AFII: [number, number, number][] = [
  [57381, 0x66a, 1], [57388, 0x60c, 1], [57392, 0x660, 10], [57403, 0x61b, 1], [57407, 0x61f, 1], [57409, 0x621, 26], [57440, 0x640, 7], [57448, 0x648, 11],
  [57470, 0x647, 1], [57505, 0x6a4, 1], [57506, 0x67e, 1], [57507, 0x686, 1], [57508, 0x698, 1], [57509, 0x6af, 1], [57511, 0x679, 1], [57512, 0x688, 1],
  [57513, 0x691, 1], [57514, 0x6ba, 1], [57519, 0x6d2, 1], [57534, 0x6d5, 1],
]

/** What an Arabic glyph's name stands for, or what `uni…` names of any script do. '' for another name. */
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
  const arabic = /^(.+?)(?:isolated|initial|medial|final)?arabic$/.exec(name)?.[1] ?? ''
  if (NAMED[arabic]) return String.fromCharCode(NAMED[arabic])
  // "lamalefisolatedarabic" is two letters.
  const second = arabic.startsWith('lam') && NAMED[arabic.slice(3)]
  return second ? `\u0644${String.fromCharCode(second)}` : ''
}
