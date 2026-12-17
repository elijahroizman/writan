// The sheet workflow for the instrumented main build; desktop/app/src/probe.rs
// runs the same steps in the GPUI app. Each step waits for two frames.
import { invoke } from '@tauri-apps/api/core'
import { writeFile } from './lib/platform'

localStorage.setItem('workspace.setupDone', '2')
const frame = () => new Promise(resolve => requestAnimationFrame(resolve))
const frames = async () => { await frame(); await frame() }
async function until(check) {
  const start = performance.now()
  do {
    await frame()
    if (check()) return
  } while (performance.now() - start < 30000)
  throw Error(String(check))
}

async function runComparison(path) {
  const result = {}
  const write = (suffix, data) => writeFile(path + suffix, data, { noClobber: true })
  try {
    await until(() => window.__workspace && document.querySelector('.app'))
    const ws = window.__workspace.useWorkspace
    let t = performance.now()
    await ws.getState().openPaths([path + '.xlsx'])
    await until(() => window.__sheets && document.querySelector('.view[data-active="true"] .sg-cells')?.childElementCount)
    await frames()
    result.open = performance.now() - t
    const e = window.__sheets
    // Twenty committed cells, each drawn before the next.
    t = performance.now()
    for (let i = 0; i < 20; i++) {
      e.run({ cmd: 'input', sheet: 0, row: i, col: 1, text: `Unsaved draft ${i}` })
      await frames()
    }
    result.type = performance.now() - t
    const box = document.querySelector('.view[data-active="true"] .sg-scroller')
    t = performance.now()
    box.scrollTop = box.scrollHeight * 0.5
    await until(() => box.scrollTop > 0)
    await frames()
    result.scroll = performance.now() - t
    const { activeId } = ws.getState()
    const editor = window.__workspace.getEditor(activeId)
    t = performance.now()
    await write('.saved.xlsx', await editor.getBytes())
    result.save = performance.now() - t
    t = performance.now()
    await write('.csv', editor.exportCsv())
    result.export = performance.now() - t
    result.rows = e.geometryOf(0).info.content[0]
  } catch (err) {
    result.error = String(err)
  }
  await write('.json', new TextEncoder().encode(JSON.stringify(result)))
}

invoke('comparison_path').then(path => path && runComparison(path))
