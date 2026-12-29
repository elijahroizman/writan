// What a pasted video link is saved as and played from (src/editors/pptx/video.ts):
//
//   node --test tests/properties/video-link.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'

const { parseVideoLink } = await import('../../src/editors/pptx/video.ts')

const is = (pasted, saved, player) => {
  const { url, embedUrl } = parseVideoLink(pasted)
  assert.deepEqual([url, embedUrl], [saved, player], pasted)
  // The slideshow reads the saved link, not the pasted one.
  assert.equal(parseVideoLink(url).embedUrl, player, `${pasted}, once saved`)
}

test('a link to an unlisted Vimeo video keeps its code', () => {
  for (const pasted of [
    'https://vimeo.com/123456/abcdef0123',
    'vimeo.com/123456/abcdef0123/',
    'https://vimeo.com/123456/abcdef0123?share=copy&fl=sv',
    'https://vimeo.com/manage/videos/123456/abcdef0123',
    'https://vimeo.com/123456?h=abcdef0123',
    'https://player.vimeo.com/video/123456?h=abcdef0123',
    'https://player.vimeo.com/video/123456?title=0&h=abcdef0123&badge=0',
  ]) is(pasted, 'https://vimeo.com/123456/abcdef0123', 'https://player.vimeo.com/video/123456?h=abcdef0123&autoplay=1')
  is('https://vimeo.com/581039021/9603038895', 'https://vimeo.com/581039021/9603038895', 'https://player.vimeo.com/video/581039021?h=9603038895&autoplay=1')
})

test('a link to a public Vimeo video has none', () => {
  for (const pasted of ['https://vimeo.com/123456', 'https://vimeo.com/channels/staffpicks/123456', 'https://player.vimeo.com/video/123456?autoplay=1', 'https://vimeo.com/123456/likes', 'https://vimeo.com/123456?h=%26x'])
    is(pasted, 'https://vimeo.com/123456', 'https://player.vimeo.com/video/123456?autoplay=1')
})
