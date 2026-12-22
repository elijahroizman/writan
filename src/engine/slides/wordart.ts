// The outlines of WordArt's letters, which the engine bends into their shape and draws as paths
// (crates/office-slides/src/view/wordart.rs). They come from the fonts a PDF embeds, through the PDF
// module: the document's own font when the app can read it, or the bundled font that stands in for it.

import { pdfEngineClient } from '../../lib/pdf/client'
import { loadFontsForDocument } from '../../lib/pdf/fonts'

/** The engine's `requests` (`takeWantedOutlines`) answered, for `giveOutlines`. */
export async function textOutlines(requests: string): Promise<string> {
  const texts = JSON.parse(requests) as { font: string; text: string }[]
  const fonts = await loadFontsForDocument(texts, texts.map((t) => t.text))
  return pdfEngineClient.textOutlines(requests, fonts)
}
