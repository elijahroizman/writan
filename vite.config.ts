import { defineConfig } from 'vite'
import type { Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import { execFileSync } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import { extname, join, normalize, resolve } from 'node:path'
import { engineId } from './scripts/engine-id.mjs'

const { version } = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')) as { version: string }
/** Which engine this build has, to edit together only with copies that have the same (scripts/engine-id.mjs). */
const engine = engineId(import.meta.dirname)
/** The commit being built, so agents can fetch the source that matches the app (`frontendKit`). */
const commit = (() => {
  try {
    return execFileSync('git', ['rev-parse', 'HEAD'], { cwd: import.meta.dirname, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim()
  } catch {
    return ''
  }
})()

const host = process.env.TAURI_DEV_HOST
/** The web build for guests of a shared document (`npm run build:web`, docs/internals/web.md). */
const web = process.env.VITE_WEB === '1'
/** A build for macOS or Windows: Tauri passes the platform to `npm run build` (src/lib/ocr/system.ts). */
const systemOcr = !web && ['darwin', 'windows'].includes(process.env.TAURI_ENV_PLATFORM ?? '')
const interLatinUnicodeRange = (() => {
  const css = readFileSync(new URL('./node_modules/@fontsource-variable/inter/opsz.css', import.meta.url), 'utf8')
  const block = /@font-face\s*{[^}]*inter-latin-opsz-normal[^}]*}/.exec(css)?.[0]
  const range = /unicode-range:\s*([^;]+)/.exec(block ?? '')?.[1]?.trim()
  if (!range) throw new Error('The Inter Latin font face is missing its unicode range.')
  return range
})()

/**
 * macOS and Windows read scans with the system's own text recognition (src/lib/ocr/system.ts), so
 * their builds get tesseractStub.ts wherever tesseract.ts is imported, and carry neither
 * Tesseract's engine nor its English data.
 */
function systemOcrBuild(): Plugin {
  const tesseract = resolve(import.meta.dirname, 'src/lib/ocr/tesseract.ts')
  const stub = resolve(import.meta.dirname, 'src/lib/ocr/tesseractStub.ts')
  return {
    name: 'writan:system-ocr',
    enforce: 'pre',
    async resolveId(source, importer, options) {
      if (!systemOcr || !/[/\\]tesseract(\.ts)?$/.test(source)) return null
      const resolved = await this.resolve(source, importer, { ...options, skipSelf: true })
      return resolved && normalize(resolved.id) === tesseract ? stub : null
    },
  }
}
// Scope relay URL handling to the generated bindings. Never override the
// browser's global WebSocket or Request constructors.
function relayTransport(): Plugin {
  return {
    name: 'iroh-browser-transport',
    transform(code, id) {
      if (!id.endsWith('/src/collab/wasm/collab_wasm.js')) return
      if (!code.includes('new WebSocket(') || !code.includes('new Request(')) this.error('Check the updated iroh browser bindings.')
      return `import { relayRequest, relaySocket } from '../relayTransport'\n` +
        code.replaceAll('new WebSocket(', 'relaySocket(').replaceAll('new Request(', 'relayRequest(')
    },
  }
}

/**
 * Optional plugins are built apart from the app (`npm run plugins`, into plugins/<id>/dist)
 * and fetched when turned on. The dev and preview servers serve them at /plugins/<id>/.
 */
function servePlugins(): Plugin {
  const types: Record<string, string> = { '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.woff2': 'font/woff2', '.svg': 'image/svg+xml', '.png': 'image/png', '.wasm': 'application/wasm' }
  const middleware = (req: { url?: string }, res: import('node:http').ServerResponse, next: () => void) => {
    const m = /^\/plugins\/([a-z0-9-]+)\/([^?#]+)/.exec(req.url ?? '')
    if (!m) return next()
    const file = join(import.meta.dirname, 'plugins', m[1], 'dist', normalize(decodeURIComponent(m[2])).replace(/^(\.\.[/\\])+/, ''))
    if (!existsSync(file) || !statSync(file).isFile()) return next()
    res.setHeader('Content-Type', types[extname(file)] ?? 'application/octet-stream')
    res.end(readFileSync(file))
  }
  return {
    name: 'workspace:serve-plugins',
    configureServer: (server) => void server.middlewares.use(middleware),
    configurePreviewServer: (server) => void server.middlewares.use(middleware),
  }
}

/** The Office engines' WebAssembly, built from crates/ by scripts/engine.mjs. */
const ENGINE_DIRS = ['src/engine/wasm', 'src/lib/pdf/wasm', 'src/engine/ppt/wasm', 'src/lib/images/wasm', 'src/math/wasm']

/** A changed frontend's build (`npm run frontend`, scripts/frontend.mjs), loaded into the installed app. */
const changedFrontend = process.env.WRITAN_FRONTEND === '1'

/**
 * What get_frontend_source copies into a checkout of the source, so a changed frontend builds
 * without Rust (src-tauri/src/frontend.rs `frontend_source`): each engine's JavaScript and types,
 * kept in frontend-kit/, and its WebAssembly, which the app already has in assets/.
 * frontend-kit/manifest.json names the commit the app was built from, so agents fetch the same source,
 * and lists each file's place in the source and in the app.
 */
function frontendKit(): Plugin {
  let outDir = 'dist'
  return {
    name: 'writan:frontend-kit',
    apply: 'build',
    configResolved: (config) => void (outDir = resolve(config.root, config.build.outDir)),
    closeBundle() {
      const assets = existsSync(join(outDir, 'assets')) ? readdirSync(join(outDir, 'assets')) : []
      const files: { to: string; from: string }[] = []
      for (const dir of ENGINE_DIRS) {
        const source = join(import.meta.dirname, dir)
        if (!existsSync(source)) throw new Error(`${dir} is missing. Run npm run engine first.`)
        for (const name of readdirSync(source).sort()) {
          if (name.endsWith('.stamp.json')) continue
          const to = `${dir}/${name}`
          if (name.endsWith('.wasm')) {
            const stem = name.slice(0, -'.wasm'.length)
            const built = assets.filter((a) => a.startsWith(`${stem}-`) && a.endsWith('.wasm'))
            if (built.length !== 1) throw new Error(`Expected one built copy of ${to} in assets/, found ${built.length}.`)
            files.push({ to, from: `assets/${built[0]}` })
          } else {
            mkdirSync(join(outDir, 'frontend-kit', dir), { recursive: true })
            cpSync(join(source, name), join(outDir, 'frontend-kit', dir, name))
            files.push({ to, from: `frontend-kit/${to}` })
          }
        }
      }
      writeFileSync(join(outDir, 'frontend-kit', 'manifest.json'), `${JSON.stringify({ commit, files }, null, 2)}\n`)
    },
  }
}

/** Says which Writan a changed frontend was built for. The app loads only its own version's. */
function frontendManifest(): Plugin {
  let outDir = 'dist-frontend'
  return {
    name: 'writan:frontend-manifest',
    apply: 'build',
    configResolved: (config) => void (outDir = resolve(config.root, config.build.outDir)),
    closeBundle() {
      writeFileSync(join(outDir, 'writan-frontend.json'), `${JSON.stringify({ writan: version, commit, built: new Date().toISOString() }, null, 2)}\n`)
    },
  }
}

/** Says which engine a web build has, for `webBuildFor` in src/collab/version.ts to find out before offering it. */
function webBuild(): Plugin {
  return {
    name: 'writan:web-build',
    apply: 'build',
    generateBundle() {
      this.emitFile({ type: 'asset', fileName: 'engine.json', source: `${JSON.stringify({ engine, version })}\n` })
    },
  }
}

export default defineConfig({
  plugins: [
    react(),
    systemOcrBuild(),
    ...(web ? [relayTransport()] : []),
    // Home uses Inter on Linux and Windows. Start its Latin face with the shell so the
    // buttons don't move when the font replaces the system fallback after first paint.
    !web && {
      name: 'writan:preload-ui-font',
      apply: 'build',
      transformIndexHtml: {
        order: 'pre',
        handler(_, ctx) {
          if (ctx.path !== '/index.html') return
          const preload = { tag: 'link', attrs: { rel: 'preload', as: 'font', type: 'font/woff2', crossorigin: '', href: '/node_modules/@fontsource-variable/inter/files/inter-latin-opsz-normal.woff2' } }
          return [
            { tag: 'template', attrs: { id: 'writan-inter-preload' }, children: [preload] },
            {
              tag: 'script',
              children: `(()=>{const p=navigator.platform||navigator.userAgent;if(!/Win/.test(p)&&!(/Linux/.test(p)&&!/Android/.test(navigator.userAgent)))return;const link=document.getElementById('writan-inter-preload').content.firstElementChild;const face=new FontFace('Inter Variable','url("'+link.href+'") format("woff2-variations")',{style:'normal',weight:'100 900',display:'swap',unicodeRange:${JSON.stringify(interLatinUnicodeRange)}});document.fonts.add(face);face.load()})()`,
            },
          ]
        },
      },
    },
    servePlugins(),
    ...(web ? [webBuild()] : changedFrontend ? [frontendManifest()] : [frontendKit()]),
  ],
  define: { __APP_VERSION__: JSON.stringify(version), __ENGINE_ID__: JSON.stringify(engine), __SYSTEM_OCR__: JSON.stringify(systemOcr) },
  clearScreen: false,
  resolve: {
    alias: {
      // Joining over the internet from a browser: iroh in WebAssembly, built only for the web build.
      'virtual:collab-wasm': resolve(import.meta.dirname, web ? 'src/collab/wasm/collab_wasm.js' : 'src/collab/webJoinStub.ts'),
      // The web build has its own shell, so desktop App.tsx is never bundled into dist-web.
      'virtual:app-shell': resolve(import.meta.dirname, web ? 'src/web/WebApp.tsx' : 'src/App.tsx'),
    },
  },
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: 'ws', host, port: 1421 } : undefined,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  envPrefix: ['VITE_', 'TAURI_ENV_*'],
  build: {
    // Safari 16.4 ships with macOS 13.3, the oldest version with WebAssembly SIMD128 support.
    target: 'safari16.4',
    chunkSizeWarningLimit: 4000,
    sourcemap: false,
    // The desktop app also has headless.html, the page `writan check` and `writan render` load.
    rollupOptions: web ? undefined : { input: { main: resolve(import.meta.dirname, 'index.html'), headless: resolve(import.meta.dirname, 'headless.html') } },
  },
  worker: { format: 'es' },
})
