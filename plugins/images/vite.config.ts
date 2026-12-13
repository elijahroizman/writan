// Builds the Images plugin into plugins/images/dist (see plugins/shared/vite.ts). It's bundled:
// the app's own build runs this and copies dist into the app (bundledPlugins in vite.config.ts).
// libheif is a worker of its own, loaded only for HEIC photos neither the web view nor the system can read.
// Its URL is relative, as the plugin isn't served from the app's root.

import { pluginConfig } from '../shared/vite.ts'

export default pluginConfig(import.meta.url, { base: './', worker: { format: 'es' } })
