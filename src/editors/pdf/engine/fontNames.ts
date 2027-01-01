// What a PDF font's name says about its style.

/** `-Medi` and `-Demi` are the bold of the Times, Helvetica and Avant Garde copies TeX embeds. */
export const BOLD_NAME = /bold|black|heavy|semibold|demibold|demi\b|extrabold|ultrabold|-(medi|demi)(ital|obli)?$|[-,](bd|de|dm|hv|blk)(it|ital|obl)?$|\.bi?$/i
/** Names that settle it: PDFium reads a font's weight off how thick its stems are, and gets it wrong. */
export const PLAIN_NAME = /regular|roman|book|light|medium|normal|[-,](rg|me|lt|bk)$|(^|[-,a-z ])(italic|ital|it|oblique|obl)$/i
export const ITALIC_NAME = /italic|oblique|kursiv|-(regu|medi|demi|book)(ital|obli)$|\.b?i$/i
