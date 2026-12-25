// Serves one build for perf-compare.mjs with Vite's preview server, as `vite preview` does, and
// tells it each path a page asks for, so it knows which of the build's files a scenario ran.
//
//   node scripts/perf-serve.mjs <dist> <port>     (needs an IPC channel to report on)
import { fileURLToPath } from 'node:url'
import { preview } from 'vite'

const [outDir, port] = process.argv.slice(2)
const server = await preview({
  root: fileURLToPath(new URL('../', import.meta.url)),
  build: { outDir },
  preview: { host: '127.0.0.1', port: Number(port), strictPort: true },
  plugins: [
    {
      name: 'writan:report-requests',
      configurePreviewServer: ({ middlewares }) => void middlewares.use((req, _res, next) => {
        process.send?.({ path: req.url ?? '/' })
        next()
      }),
    },
  ],
})
server.printUrls()
