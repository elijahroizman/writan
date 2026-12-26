// Runtime icon variants. Requires npm ci.
// Render Logo itself so its geometry, colors and tile edges remain the source of truth, placed on
// the grids of the bundled icons, so the Dock and taskbar show a chosen icon at their size:
// - variants/*.png, for macOS: assets/app-icon.svg's 824 px tile with a shadow on a 1024 px canvas.
// - variants/full/*.png, for Windows and Linux: assets/app-icon-full.svg's 960 px tile, no shadow.
// - dev-app/*, Writan Dev's bundled icons (src-tauri/tauri.dev-app.conf.json): the dark one of each in
//   the colors its theme gives the logo.
import '../tests/properties/ts-loader.mjs'
import { spawnSync } from 'node:child_process'
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import React from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { transformWithOxc } from 'vite'

const source = await readFile(new URL('../src/components/ui.tsx', import.meta.url), 'utf8')
// Load only the brand block, without the rest of the UI's browser dependencies.
const brand = source.match(/export type LogoVariant\b[\s\S]*?(?=export function KindIcon\b)/)?.[0]
if (!brand) throw new Error('Could not find Logo in src/components/ui.tsx')
// Logo draws the shapes and colors from src/lib/logo.ts; the brand's colors stand in for the theme's.
const shapes = (await readFile(new URL('../src/lib/logo.ts', import.meta.url), 'utf8')).replace(/^export /gm, '')
const { code } = await transformWithOxc(`${shapes}\n${brand}`, 'logo.tsx', { jsx: { runtime: 'classic' } })
const { Logo } = await import(`data:text/javascript;base64,${Buffer.from(`import React from ${JSON.stringify(import.meta.resolve('react'))};\n${code}`).toString('base64')}`)
const grids = [
  { output: new URL('../src-tauri/icons/variants/', import.meta.url), offset: 100, scale: 4.12, shadow: true },
  { output: new URL('../src-tauri/icons/variants/full/', import.meta.url), offset: 32, scale: 4.8, shadow: false },
]
const { DEV_THEME, themeVars } = await import(new URL('../src/lib/themeRuntime.ts', import.meta.url))
const devColors = themeVars(DEV_THEME, 'dark')
const devOutput = new URL('../src-tauri/icons/dev-app/', import.meta.url)
const work = await mkdtemp(join(tmpdir(), 'writan-icons-'))

try {
  for (const { output, offset, scale, shadow } of grids) {
    await mkdir(output, { recursive: true })
    for (const variant of ['dark', 'blue', 'light', 'dev']) {
      const dev = variant === 'dev'
      // resvg has no custom properties: use each one's fallback, the brand's color, or Writan Dev's.
      const logo = renderToStaticMarkup(React.createElement(Logo, { variant: dev ? 'dark' : variant, size: 200 })).replace(/var\((--[\w-]+),\s*(#[0-9a-fA-F]{3,8})\)/g, (_, name, brand) => (dev && devColors[name]) || brand)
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
      const dir = join(work, `${offset}-${variant}`)
      const file = `${dir}.svg`
      await writeFile(file, svg)
      // The Tauri CLI renders with resvg, as it does for the bundled icons; its icon.png is 512 px.
      const result = spawnSync('npx', ['tauri', 'icon', file, '-o', dir], { encoding: 'utf8' })
      if (result.error) throw result.error
      if (result.status !== 0) throw new Error(result.stderr || `tauri icon exited with ${result.status}`)
      if (dev) {
        await mkdir(devOutput, { recursive: true })
        const files = shadow ? [['icon.icns', 'icon.icns'], ['icon.png', 'mac.png']] : ['32x32.png', '128x128.png', '128x128@2x.png', 'icon.ico', 'icon.png'].map((name) => [name, name])
        for (const [from, to] of files) await copyFile(join(dir, from), new URL(to, devOutput))
        continue
      }
      const png = fileURLToPath(new URL(`${variant}.png`, output))
      await copyFile(join(dir, 'icon.png'), png)
      console.log(png)
    }
  }
} finally {
  await rm(work, { recursive: true, force: true })
}
