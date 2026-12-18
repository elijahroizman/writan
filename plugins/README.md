# Plugin authoring guide

Each folder here is an optional downloaded plugin that adds a file type. Its editor follows the contract in `src/plugins/api.ts`, whose comments are the API reference, and it's listed in `src/plugins/catalog.ts`. Word, PowerPoint, Excel, PDF, Markdown, text and images are built in and have their editors in `src/editors` instead.

## How plugins reach users

Optional plugins (`source.type === 'download'` in `src/plugins/catalog.ts`) are off until the user turns them on, then fetched as a signed archive from this repository's releases. The desktop app downloads no plugins: its LaTeX support is built in (`desktop/app/src/settings_latex.rs`) and turned on in Settings.

`tests/repo/check-plugins.test.mjs` checks that each plugin's `plugin.json`, catalog entry, build script, `--kind-<id>` color and file associations agree.

## Making a plugin

1. `npm run plugin:new -- <id> "<Name>" <ext>` copies `plugins/template` and prints what to add elsewhere. Add the plugin's npm packages to `PLUGIN_PACKAGES` in `scripts/licenses.mjs` too.
2. Write the editor in `plugins/<id>/index.ts`. `plugins/shared` has the Vite config every plugin uses and a source-and-preview layout with sidebar helpers. Show errors in the sidebar, not in a popup over the preview.
3. For a downloaded plugin, set `size` in `plugin.json` to the size of the zipped `plugins/<id>/dist` in bytes; a plain zip is fine for measuring. Merging a new `version` to `main` publishes it, signed (`.github/workflows/plugins.yml`), and that release has to exist before an app release that names the version ships.
4. Bump `version` in `plugin.json` whenever the plugin's behaviour changes, or users keep the old download.
5. Test in the browser (`npm run dev`) and the real app (`npm run app:dev`).

## Rules learned

- Nothing loads from the network: the app's CSP blocks it. Bundle fonts and other files with the plugin.
- Add a plugin's styles to the page once, not once per tab.
