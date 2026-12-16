// Run only in a disposable checkout of the pinned baseline. Reuse the desktop
// startup benchmark's opt-in, isolated launch and the browser suite's hooks.
import { readFileSync, writeFileSync, appendFileSync } from 'node:fs'
const lib = 'src-tauri/src/lib.rs'
const source = readFileSync(lib, 'utf8')
const start = source.indexOf('let _ = webview.eval(', source.indexOf('if perf_for_page_load.is_some()'))
const end = source.indexOf('\n            }', start)
if (start < 0 || end < 0) throw Error('Cannot find desktop startup probe')
writeFileSync(lib, source.slice(0, start) + `
                let path = serde_json::to_string(&perf_for_page_load).unwrap();
                let _ = webview.eval(format!("window.runComparison({path})"));` + source.slice(end))
appendFileSync('src/main.tsx', "\nimport './comparison.js'\n")
writeFileSync('src/comparison.js', readFileSync(new URL('main.js', import.meta.url)))
