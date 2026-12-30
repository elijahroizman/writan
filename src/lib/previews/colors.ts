// Which colors a file's preview has: those its pages have on screen (engine/pageColors.ts).

import { darkPage, pdfDarkPage, useDarkPage, usePdfDarkPage } from '../../engine/pageColors'

const isPdf = (kind: string) => kind === 'pdf' || kind === 'latex'

/** The dark page's colors a preview of this kind is drawn in now, or null for the real ones. A picture is always itself. */
export const previewPage = (kind: string) => (kind === 'image' ? null : isPdf(kind) ? pdfDarkPage() : darkPage())

/** Whether previews of a kind are dark, for a component, which draws again when that changes. */
export function useDarkPreviews(): (kind: string) => boolean {
  useDarkPage()
  usePdfDarkPage()
  return (kind) => !!previewPage(kind)
}
