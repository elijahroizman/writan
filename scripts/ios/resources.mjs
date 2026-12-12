// Bundle the same colour-only theme reader as desktop for JavaScriptCore. No DOM or editor required.
import { build } from 'vite'
import { writeFile } from 'node:fs/promises'
import { PRESET_THEMES } from '../../src/lib/themeRuntime.ts'

await writeFile('dist-mobile/palettes.json', JSON.stringify(PRESET_THEMES.map(theme => ({ ...theme, custom: false }))))
await build({
  configFile: false,
  publicDir: false,
  build: {
    outDir: 'dist-mobile',
    emptyOutDir: false,
    lib: { entry: 'src/lib/themes.ts', formats: ['iife'], name: 'WritanThemes', fileName: () => 'theme-reader.js' },
  },
})
