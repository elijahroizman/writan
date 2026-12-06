// Lets Node import Writan's TypeScript sources directly: Node strips the types itself, and these
// hooks add what Vite would — extensionless imports, JSON imports, `import.meta.env`, and an empty
// module for asset imports such as `?url`. JSX (.tsx) isn't supported, so tests import plain .ts.

import { existsSync, readFileSync } from 'node:fs'
import { registerHooks } from 'node:module'
import { fileURLToPath } from 'node:url'

const EMPTY = 'data:text/javascript,export default ""'

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.includes('?') || specifier.endsWith('.css')) return { url: EMPTY, shortCircuit: true }
    try {
      return next(specifier, context)
    } catch (error) {
      if (!context.parentURL || !/^\.{0,2}\//.test(specifier)) throw error
      for (const ext of ['.ts', '/index.ts']) {
        const url = new URL(specifier + ext, context.parentURL)
        if (existsSync(fileURLToPath(url))) return { url: url.href, shortCircuit: true }
      }
      throw error
    }
  },
  load(url, context, next) {
    if (url.startsWith('file:') && !url.includes('/node_modules/')) {
      if (url.endsWith('.json')) return { format: 'module', source: `export default ${readFileSync(new URL(url), 'utf8')}`, shortCircuit: true }
      if (url.endsWith('.ts')) {
        const source = readFileSync(new URL(url), 'utf8').replaceAll('import.meta.env', '({})')
        return { format: 'module-typescript', source, shortCircuit: true }
      }
    }
    return next(url, context)
  },
})
