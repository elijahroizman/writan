#!/usr/bin/env node
// Builds Writan's frontend on its own into dist-frontend/, for the installed app to load as a
// changed interface (src-tauri/src/frontend.rs). It needs no Rust: an agent's get_frontend_source
// copies the installed app's Office engines into this checkout first. --watch builds again on
// every save, and the app reloads when the build changes.

import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { join } from 'node:path'

const root = join(import.meta.dirname, '..')
const engines = ['src/engine/wasm/office_word_wasm.js', 'src/engine/wasm/engine-id.json', 'src/lib/pdf/wasm/office_pdf_wasm.js', 'src/engine/ppt/wasm/office_ppt_wasm.js', 'src/engine/ppt/wasm/office_import_wasm.js', 'src/engine/crypt/wasm/office_crypt_wasm.js', 'src/lib/images/wasm/office_images_wasm.js', 'src/math/wasm/office_math_wasm.js']
const missing = engines.filter((file) => !existsSync(join(root, file)))
if (missing.length) {
  console.error(`The Office engines are missing (${missing.join(', ')}). Have your agent call get_frontend_source with this folder, or build them with npm run engine.`)
  process.exit(1)
}

const watch = process.argv.includes('--watch')
const vite = join(root, 'node_modules', 'vite', 'bin', 'vite.js')
const child = spawn(process.execPath, [vite, 'build', '--outDir', 'dist-frontend', '--emptyOutDir', ...(watch ? ['--watch'] : [])], {
  cwd: root,
  // The platform picks the text recognition, as `tauri build` does (src/lib/ocr/system.ts).
  env: { ...process.env, WRITAN_FRONTEND: '1', TAURI_ENV_PLATFORM: process.env.TAURI_ENV_PLATFORM ?? { darwin: 'darwin', win32: 'windows' }[process.platform] ?? 'linux' },
  stdio: 'inherit',
})
child.on('exit', (code, signal) => process.exit(code ?? (signal ? 1 : 0)))
