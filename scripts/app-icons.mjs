// Runtime icon variants. Requires npm ci.
// Render Logo itself so its geometry, colors and tile edges remain the source of truth, placed on
// the grids of the bundled icons, so the Dock and taskbar show a chosen icon at their size:
// - variants/*.png, for macOS: assets/app-icon.svg's 824 px tile with a shadow on a 1024 px canvas.
// - variants/full/*.png, for Windows and Linux: assets/app-icon-full.svg's 960 px tile, no shadow.
import { Resvg } from '@resvg/resvg-js'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import React from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { transformWithOxc } from 'vite'

const source = await readFile(new URL('../src/components/ui.tsx', import.meta.url), 'utf8')
// Load only the brand block, without the rest of the UI's browser dependencies.
const brand = source.match(/export type LogoVariant\b[\s\S]*?(?=export function Wordmark\b)/)?.[0]
if (!brand) throw new Error('Could not find Logo in src/components/ui.tsx')
// Logo draws the shapes and colors from src/lib/logo.ts; the brand's colors stand in for the theme's.
const shapes = (await readFile(new URL('../src/lib/logo.ts', import.meta.url), 'utf8')).replace(/^export /gm, '')
const { code } = await transformWithOxc(`${shapes}\n${brand}`, 'logo.tsx', { jsx: { runtime: 'classic' } })
const { Logo } = await import(`data:text/javascript;base64,${Buffer.from(`import React from ${JSON.stringify(import.meta.resolve('react'))};\n${code}`).toString('base64')}`)
const grids = [
  { output: new URL('../desktop/services/icons/variants/', import.meta.url), offset: 100, scale: 4.12, shadow: true },
  { output: new URL('../desktop/services/icons/variants/full/', import.meta.url), offset: 32, scale: 4.8, shadow: false },
]
for (const { output, offset, scale, shadow } of grids) {
  await mkdir(output, { recursive: true })
  for (const variant of ['dark', 'blue', 'light']) {
    // resvg has no custom properties: use each one's fallback, the brand's color.
    const logo = renderToStaticMarkup(React.createElement(Logo, { variant, size: 200 })).replace(/var\(--[\w-]+,\s*(#[0-9a-fA-F]{3,8})\)/g, '$1')
    // Logo's contents, with the shadow on its tile (the first rect), as in assets/app-icon.svg.
    const inner = logo.replace(/^<svg[^>]*>|<\/svg>$/g, '')
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
<defs>
  <filter id="iconShadow" x="-10%" y="-10%" width="120%" height="125%">
    <feDropShadow dx="0" dy="12" stdDeviation="14" flood-color="#000" flood-opacity="0.3"/>
  </filter>
</defs>
<g transform="translate(${offset} ${offset}) scale(${scale})">${shadow ? inner.replace('<rect ', '<rect filter="url(#iconShadow)" ') : inner}</g>
</svg>`
    const png = fileURLToPath(new URL(`${variant}.png`, output))
    await writeFile(png, new Resvg(svg, { fitTo: { mode: 'width', value: 512 } }).render().asPng())
    console.log(png)
  }
}
