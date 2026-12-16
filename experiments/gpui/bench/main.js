// Imported only in the instrumented main build.
import { invoke } from '@tauri-apps/api/core'
import { writeFile } from './lib/platform'

localStorage.setItem('workspace.setupDone', '2')
const frame = () => new Promise(resolve => requestAnimationFrame(resolve))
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
    await ws.getState().openPaths([path + '.docx'])
    await until(() => document.querySelector('.view[data-active="true"] .docx-page-content span') && window.__docxEditor && !window.__docxEditor.progressive)
    await frame()
    result.open = performance.now() - t
    const editor = window.__docxEditor
    result.pages = editor.sizes.length
    t = performance.now()
    editor.run({ cmd: 'insertText', text: 'Unsaved draft ' })
    await until(() => document.querySelector('.view[data-active="true"] .docx-page-content')?.textContent.includes('Unsaved draft'))
    await frame()
    result.edit = performance.now() - t
    const box = document.querySelector('.view[data-active="true"] .docx-viewport')
    t = performance.now()
    box.scrollTop = box.scrollHeight * 0.5
    await until(() => box.scrollTop > 0 && [...box.querySelectorAll('.docx-page')].some(page => {
      const r = page.getBoundingClientRect()
      const v = box.getBoundingClientRect()
      return r.bottom > v.top && r.top < v.bottom && page.querySelector('.docx-page-content span')
    }))
    await frame()
    result.scroll = performance.now() - t
    t = performance.now()
    await write('.saved.docx', await editor.save())
    result.save = performance.now() - t
    const { tabs, activeId } = ws.getState()
    t = performance.now()
    const { convertTab } = await import('./lib/convert')
    const { bytes } = await convertTab(tabs.find(tab => tab.id === activeId), 'txt')
    await write('.txt', bytes)
    result.export = performance.now() - t
  } catch (e) {
    result.error = String(e)
  }
  await write('.json', new TextEncoder().encode(JSON.stringify(result)))
}

invoke('comparison_path').then(path => path && runComparison(path))
