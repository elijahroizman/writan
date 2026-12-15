import { build, defineConfig } from 'vite'
import type { Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, statSync, writeFileSync } from 'node:fs'
import { dirname, extname, join, normalize, relative, resolve } from 'node:path'

const { version } = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')) as { version: string }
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
const ios = process.env.VITE_IOS === '1' && process.env.VITE_MOBILE === '1'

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
 * Plugins are built apart from the app (`npm run plugins`, into plugins/<id>/dist).
 * Download plugins are fetched when turned on. Ones with `"bundled": true` (Images) are
 * copied into the app (see bundledPlugins). The dev and preview servers serve both at
 * /plugins/<id>/.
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

function sha256File(filePath: string): string {
  return createHash('sha256').update(readFileSync(filePath)).digest('hex')
}

function listFilesRecursive(dir: string, ignore?: Set<string>, base = dir): string[] {
  if (!existsSync(dir)) return []
  const files: string[] = []
  for (const name of readdirSync(dir).sort()) {
    if (name.startsWith('.') || ignore?.has(name)) continue
    const full = join(dir, name)
    const st = statSync(full)
    if (st.isDirectory()) files.push(...listFilesRecursive(full, ignore, base))
    else if (st.isFile()) files.push(relative(base, full).replaceAll('\\', '/'))
  }
  return files
}

function collectModulePaths(result: unknown): string[] {
  const outputs = Array.isArray(result) ? result : [result]
  const found = new Set<string>()
  for (const out of outputs) {
    const chunks = (out as { output?: Array<{ moduleIds?: string[]; modules?: Record<string, unknown> }> })?.output
    if (!Array.isArray(chunks)) continue
    for (const chunk of chunks) {
      for (const id of [...(chunk.moduleIds ?? []), ...Object.keys(chunk.modules ?? {})]) {
        if (!id || id.startsWith('\0')) continue
        const clean = id.split('?', 1)[0]
        if (existsSync(clean) && statSync(clean).isFile()) found.add(clean)
      }
    }
  }
  return [...found]
}

interface PluginBuildCache {
  inputs: Record<string, string>
  pluginFiles: string[]
  outputs: Record<string, string>
}

function isPluginCacheFresh(cacheFile: string, pluginDir: string, distDir: string, ignore: Set<string>): boolean {
  if (!existsSync(cacheFile) || !existsSync(distDir)) return false
  try {
    const cache = JSON.parse(readFileSync(cacheFile, 'utf8')) as PluginBuildCache
    if (!cache?.inputs || !Array.isArray(cache.pluginFiles) || !cache.outputs) return false
    const currentPluginFiles = listFilesRecursive(pluginDir, ignore)
    if (currentPluginFiles.length !== cache.pluginFiles.length || currentPluginFiles.some((f, i) => f !== cache.pluginFiles[i])) {
      return false
    }
    for (const [filePath, expectedHash] of Object.entries(cache.inputs)) {
      if (!existsSync(filePath) || sha256File(filePath) !== expectedHash) return false
    }
    const currentOutputs = listFilesRecursive(distDir)
    const expectedOutputs = Object.keys(cache.outputs).sort()
    if (currentOutputs.length !== expectedOutputs.length || currentOutputs.some((f, i) => f !== expectedOutputs[i])) {
      return false
    }
    for (const [rel, expectedHash] of Object.entries(cache.outputs)) {
      if (sha256File(join(distDir, rel)) !== expectedHash) return false
    }
    return true
  } catch {
    return false
  }
}

/** Builds each bundled plugin (`"bundled": true` in its plugin.json) when stale and copies it into the app at /plugins/<id>/. */
function bundledPlugins(): Plugin {
  let outDir = 'dist'
  return {
    name: 'workspace:bundled-plugins',
    apply: 'build',
    configResolved: (config) => void (outDir = resolve(config.root, config.build.outDir)),
    async closeBundle() {
      const repoRoot = import.meta.dirname
      const pluginsRoot = join(repoRoot, 'plugins')
      const cacheDir = join(repoRoot, 'node_modules', '.cache')
      const sharedFiles = [
        ...listFilesRecursive(join(pluginsRoot, 'shared')).map((rel) => join(pluginsRoot, 'shared', rel)),
        join(repoRoot, 'src', 'plugins', 'api.ts'),
        join(repoRoot, 'tsconfig.json'),
        join(pluginsRoot, 'tsconfig.json'),
        join(repoRoot, 'package.json'),
        join(repoRoot, 'package-lock.json'),
        join(repoRoot, 'node_modules', '.package-lock.json'),
        join(repoRoot, 'vite.config.ts'),
      ].filter((p) => existsSync(p))
      const force = process.env.WRITAN_FORCE_PLUGINS === '1'
      const skip = new Set(['dist', 'node_modules'])

      const bundled = readdirSync(pluginsRoot).filter((id) => {
        const manifest = join(pluginsRoot, id, 'plugin.json')
        return existsSync(manifest) && Boolean((JSON.parse(readFileSync(manifest, 'utf8')) as { bundled?: boolean }).bundled)
      })

      await Promise.all(
        bundled.map(async (id) => {
          const pluginDir = join(pluginsRoot, id)
          const distDir = join(pluginDir, 'dist')
          const cacheFile = join(cacheDir, `writan-plugin-${id}.json`)
          if (force || !isPluginCacheFresh(cacheFile, pluginDir, distDir, skip)) {
            const loadedModules = new Set<string>()
            const trackModules = (): Plugin => ({
              name: 'workspace:track-plugin-modules',
              load(id) {
                if (!id || id.startsWith('\0')) return null
                const clean = id.split('?', 1)[0]
                if (existsSync(clean) && statSync(clean).isFile()) loadedModules.add(clean)
                return null
              },
            })
            const result = await build({
              configFile: join(pluginDir, 'vite.config.ts'),
              plugins: [trackModules()],
              worker: { plugins: () => [trackModules()] },
            })
            const pluginFiles = listFilesRecursive(pluginDir, skip)
            const inputSet = new Set<string>([
              ...sharedFiles,
              ...pluginFiles.map((rel) => join(pluginDir, rel)),
              ...loadedModules,
              ...collectModulePaths(result),
            ])
            const inputs: Record<string, string> = {}
            for (const filePath of [...inputSet].sort()) {
              inputs[filePath] = sha256File(filePath)
            }
            const outputs: Record<string, string> = {}
            for (const rel of listFilesRecursive(distDir)) {
              outputs[rel] = sha256File(join(distDir, rel))
            }
            mkdirSync(dirname(cacheFile), { recursive: true })
            const tmp = `${cacheFile}.tmp-${process.pid}`
            writeFileSync(tmp, JSON.stringify({ inputs, pluginFiles, outputs }))
            renameSync(tmp, cacheFile)
          }
          cpSync(distDir, join(outDir, 'plugins', id), { recursive: true })
        }),
      )
    },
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

export default defineConfig({
  plugins: [
    react(),
    systemOcrBuild(),
    ...(web && !ios ? [relayTransport()] : []),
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
    process.env.VITE_MOBILE === '1' && {
      name: 'mobile-viewport',
      transformIndexHtml: {
        order: 'pre',
        handler(html) {
          const phone = html.replace('initial-scale=1.0', 'initial-scale=1.0, viewport-fit=cover')
          return ios ? phone.replace('/src/main.tsx', '/src/mobile/ios.tsx') : phone
        },
      },
    },
    servePlugins(),
    ...(process.env.VITE_MOBILE === '1' ? [] : [bundledPlugins()]),
    ...(web ? [] : changedFrontend ? [frontendManifest()] : [frontendKit()]),
  ],
  define: { __APP_VERSION__: JSON.stringify(version), __SYSTEM_OCR__: JSON.stringify(systemOcr) },
  clearScreen: false,
  resolve: {
    alias: {
      // Joining over the internet from a browser: iroh in WebAssembly, built only for the web build.
      'virtual:collab-wasm': resolve(import.meta.dirname, web && !ios ? 'src/collab/wasm/collab_wasm.js' : 'src/collab/webJoinStub.ts'),
      // The web build has its own shell, so desktop App.tsx is never bundled into dist-web.
      'virtual:app-shell': resolve(import.meta.dirname, process.env.VITE_MOBILE === '1' ? 'src/mobile/MobileApp.tsx' : web ? 'src/web/WebApp.tsx' : 'src/App.tsx'),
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
