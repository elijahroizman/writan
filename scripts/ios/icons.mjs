// Package the desktop logo artwork as iOS alternate icons. Only bundled icons can be selected at runtime.
// Run with Node 24 after npm ci when the built-in palettes or logo paths change.
import { execFileSync } from 'node:child_process'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { PNG } from 'playwright-core/lib/utilsBundle'
import { LOGO_PATHS, LOGO_SHADES } from '../../src/lib/logo.ts'
import { logoShades, PRESET_THEMES } from '../../src/lib/themeRuntime.ts'

const catalog = 'ios/App/App/Assets.xcassets'
const work = await mkdtemp(join(tmpdir(), 'writan-icons-'))
const names = []
try {
  for (const theme of PRESET_THEMES) {
    const brand = theme.id === 'workspace'
    const shades = brand ? Object.fromEntries(Object.entries(LOGO_SHADES).map(([k, v]) => [k, v[1]])) : logoShades(theme.accent)
    for (const style of ['Light', 'Colour', 'Dark']) {
      const primary = brand && style === 'Dark'
      const name = primary ? 'AppIcon' : 'Writan-' + theme.id + '-' + style
      if (!primary) names.push(name)
      const tile = style === 'Light' ? '#f5f5f7' : style === 'Colour' ? shades.front : '#1c1c1c'
      const colors = style === 'Colour'
        ? { left: '#fff', right: shades.paleRight, front: shades.paleFront, back: shades.paleBack }
        : shades
      const paths = ['left', 'right', 'gap', 'front', 'back'].map((part, i) => {
        const fill = part === 'gap' ? tile : colors[part]
        return `<path d="${LOGO_PATHS[part]}" fill="${fill}" stroke="${fill}" stroke-width="${[4, 4, 9, 3, 3][i]}"/>`
      })
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 200 200">
        <rect width="200" height="200" fill="${tile}"/>
        <g transform="translate(100 102) scale(1.12) translate(-100 -102)" stroke-linejoin="round">${paths.join('')}</g></svg>`
      const file = join(work, name + '.svg')
      await writeFile(file, svg)
      execFileSync('node_modules/.bin/tauri', ['icon', file, '-o', work, '-p', '1024', '-p', '144'], { stdio: 'pipe' })
      for (const preview of [true, false]) {
        if (primary && !preview) continue
        const dir = join(catalog, preview ? name + '-preview.imageset' : name + '.appiconset')
        const filename = name + (preview ? '-preview' : '') + '.png'
        await mkdir(dir, { recursive: true })
        const png = PNG.sync.read(await readFile(join(work, preview ? '144x144.png' : '1024x1024.png')))
        await writeFile(join(dir, filename), PNG.sync.write(png, { colorType: 2 }))
        const entry = { idiom: 'universal', filename, ...(preview ? {} : { platform: 'ios', size: '1024x1024' }) }
        await writeFile(join(dir, 'Contents.json'), JSON.stringify({ images: [entry], info: { version: 1, author: 'xcode' } }) + '\n')
      }
    }
  }
  const project = 'ios/App/App.xcodeproj/project.pbxproj'
  const source = (await readFile(project, 'utf8')).replace(/^\s*ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES = .*;$/gm, '')
  await writeFile(project, source.replace(/ASSETCATALOG_COMPILER_APPICON_NAME = AppIcon;/g,
    `$&\n\t\t\t\tASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES = "${names.join(' ')}";`))
} finally {
  await rm(work, { recursive: true, force: true })
}
