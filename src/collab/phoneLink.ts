// The iPhone app's camera handoff. The QR code in the Share panel uses Writan's URL scheme so
// iOS can offer the scan directly in the app. It carries the same versioned browser link a guest
// would use; once the app opens, that web build joins the real shared document over iroh.
// Nothing about the document is read from the camera image.

import { webLink } from './webLink'

/** The deep link the iPhone app opens for `code`. */
export function phoneLink(code: string): string {
  return `writan://open-shared-document?link=${encodeURIComponent(webLink(code))}`
}
