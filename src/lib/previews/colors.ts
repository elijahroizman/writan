// Which colors a file's preview has: those its pages have on screen (engine/pageColors.ts).

import { darkPage, pdfDarkPage, useDarkPage, usePdfDarkPage } from '../../engine/pageColors'

const pageOf = (kind: string) => (kind === 'pdf' || kind === 'latex' ? pdfDarkPage() : darkPage())

/** The dark page's colors a preview of this kind is drawn in now, or null for the real ones. A picture is always itself. */
export const previewPage = (kind: string) => (kind === 'image' ? null : pageOf(kind))

/** Whether a kind's cards are dark (but for a picture itself), for a component, which draws again when that changes. */
export function useDarkPreviews(): (kind: string) => boolean {
  useDarkPage()
  usePdfDarkPage()
  return (kind) => !!pageOf(kind)
}
