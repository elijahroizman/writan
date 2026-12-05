// A quick test of whether a page can hold a search's matches, from its text remembered by the
// worker, so pages that can't are skipped without PDFium opening them.
//
// PDFium decides what matches; this only rules pages out. Whatever PDFium matches has to pass
// here, so both the page's text and the search are folded the same way, and the folding only
// ever makes more things equal than PDFium does:
//
// - PDFium matches a search's words with any spaces and line breaks between them (and none
//   between some punctuation), so all white space is left out.
// - Hyphens and the soft hyphen are left out too, in case a word broken across lines matches.
// - Letters are lower-cased, which is how PDFium ignores case. JavaScript lower-cases a few
//   letters differently from PDFium's one-letter mapping: İ becomes i and a combining dot (left
//   out here), and a word-final Σ becomes ς (made σ here).
//
// A search with matching case passes wherever it does without, so one folded text serves both.

const LEFT_OUT = /[\s\u0002\u00ad\u0307\u2010\u2011-]/g

/** The text, folded as described above. A page can hold a search's matches only if its folded text holds the folded search. */
export function searchFold(text: string): string {
  return text.toLowerCase().replace(LEFT_OUT, '').replaceAll('\u03c2', '\u03c3')
}
