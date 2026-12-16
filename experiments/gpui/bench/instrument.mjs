// Only in the pinned, disposable Actions checkout. Ask Rust for the explicit probe
// path once the app loads, so WebKit cannot race JS module initialization.
import { readFileSync, writeFileSync } from 'node:fs'
const lib = 'src-tauri/src/lib.rs'
const source = readFileSync(lib, 'utf8')
const start = source.indexOf('if perf_for_page_load.is_some()')
const end = source.indexOf('\n            }', start)
if (start < 0 || end < 0) throw Error('Cannot find desktop startup probe')
const rust = (source.slice(0, start) + source.slice(end + '\n            }'.length))
  .replace('let perf_for_page_load = perf_startup_file.clone();', '')
  .replace('perf_report_startup,', 'comparison_path, perf_report_startup,')
writeFileSync(lib, rust + `
#[tauri::command]
fn comparison_path() -> Option<String> {
    std::env::var("WRITAN_PERF_STARTUP_FILE").ok()
}
`)
const entry = 'src/main.tsx'
writeFileSync(entry, "import './comparison.js'\n" + readFileSync(entry, 'utf8'))
writeFileSync('src/comparison.js', readFileSync(new URL('main.js', import.meta.url)))
