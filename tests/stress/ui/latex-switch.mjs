// LaTeX's switch (src/state/latex.ts): opening a .tex file while it's off offers to turn it on, turning
// it on offers to install TeX, TeX removed outside Writan is noticed, and turning it off in Settings › General closes its tabs and can
// remove TeX. TeX is faked (window.__texFake).
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { launch, start, open, check, done, settled, TMP } from './harness.mjs'

const dir = join(TMP, `latex-switch-${process.pid}`)
mkdirSync(dir, { recursive: true })
const tex = join(dir, 'Pset 1.tex')
writeFileSync(tex, '\\documentclass{article}\n\\begin{document}\nHello\n\\end{document}\n')
const pdf = readFileSync(resolve(import.meta.dirname, '../samples/dark-pages.pdf')).toString('base64')

const { browser, page, logs } = await launch({
  initArg: pdf,
  init: (pdf) => {
    if (!localStorage.getItem('workspace.settings')) localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, previewDelay: 1 }))
    window.__tex = false
    const status = () => (window.__tex ? { installed: true, distribution: 'Fake TeX', engines: ['pdflatex'], ...window.__texSystem } : { installed: false, engines: [], ...window.__texSystem })
    window.__texFake = {
      status: async () => status(),
      // As src-tauri/src/tex.rs says it when the program is gone.
      compile: async () => {
        if (!window.__tex) throw "TeX isn't installed."
        return { pdf: Uint8Array.from(atob(pdf), (c) => c.charCodeAt(0)), log: '', file: 'Pset 1.tex' }
      },
      uninstallMethod: () => 'brew',
      uninstall: async () => ((window.__tex = false), status()),
    }
  },
})
await start(page)
const kinds = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.map((t) => t.kind))
const saved = () => page.evaluate(() => JSON.parse(localStorage.getItem('workspace.plugins') || '{}').latex === true)
const dialog = (name) => page.getByRole('dialog', { name }).or(page.getByRole('alertdialog', { name }))

check('LaTeX is off at first', !(await saved()))
check('Home has no New LaTeX document', (await page.getByText('New LaTeX document').count()) === 0)

// Not awaited: it resolves once the question is answered.
void open(page, tex)
await page.getByText('“Pset 1.tex” is a LaTeX document, and LaTeX is off.').waitFor()
await page.getByRole('button', { name: 'Cancel' }).click()
check('saying no leaves it off, with nothing opened', !(await saved()) && !(await kinds()).includes('latex'))

// Another file opened while it asks doesn't ask again.
const other = join(dir, 'Pset 2.tex')
writeFileSync(other, readFileSync(tex))
void open(page, tex)
await page.getByRole('button', { name: 'Turn On' }).waitFor()
void open(page, other)
await page.waitForTimeout(300)
await page.getByRole('button', { name: 'Turn On' }).click()
await dialog('Install TeX for LaTeX documents?').waitFor()
check('turning it on offers to install TeX', true)
await page.keyboard.press('Escape')
const opened = await settled(kinds, (k) => k.filter((x) => x === 'latex').length === 2)
check('both files open, having asked once', opened.filter((k) => k === 'latex').length === 2 && (await saved()) && (await page.getByRole('button', { name: 'Turn On' }).count()) === 0)
await page.evaluate(() => {
  const w = window.__workspace.useWorkspace.getState()
  const [first, second] = w.tabs.filter((t) => t.kind === 'latex')
  w.activate(first.id)
  return w.closeTab(second.id)
})
// Hidden: a saved file opens on its PDF.
await page.locator('.latex-editor .cm-content').waitFor({ state: 'attached' })
check('the editor has the source', (await page.locator('.latex-editor .cm-content').textContent()).includes('Hello'))

// ── With no TeX, then with it, then with it removed outside Writan while the document is open
const status = page.locator('.tex-status')
const install = page.locator('.tex-sidebar').getByRole('button', { name: 'Install TeX…' })
const says = async (text) => (await settled(() => status.textContent(), (t) => t.includes(text))).includes(text)
check('with no TeX, the sidebar says so and offers it', (await says('TeX isn’t installed.')) && (await install.isVisible()))
check('and so does the preview', await page.getByText('LaTeX needs TeX to make the PDF.').isVisible())

const setTex = (on) => page.evaluate((on) => void (window.__tex = on), on)
await setTex(true)
// As installing it from the offer or Settings does: the window's focus has Settings look again.
await page.keyboard.press('Control+,')
await page.getByText('Compiles with Fake TeX.').waitFor()
await page.keyboard.press('Escape')
check('installed outside the editor, the open document compiles by itself', (await says('Compiled at')) && !(await install.isVisible()))

// Find and replace, from the PDF alone: the source shows beside it.
await page.keyboard.press('Control+h')
await page.locator('.cm-search input[name=search]').fill('Hello')
await page.keyboard.press('Control+h')
check('Ctrl+H goes to the replace field', (await page.evaluate(() => document.activeElement?.getAttribute('name'))) === 'replace')
await page.keyboard.type('Goodbye')
await page.locator('.cm-search button[name=replaceAll]').click()
check('and replaces in the source', (await page.locator('.latex-editor .cm-content').textContent()).includes('Goodbye'))
check('and the view switch says so', await page.getByRole('radio', { name: 'Source and PDF' }).or(page.getByRole('button', { name: 'Source and PDF' })).first().evaluate((el) => el.getAttribute('aria-checked') === 'true' || el.getAttribute('aria-pressed') === 'true' || el.classList.contains('on')))
await page.keyboard.press('Escape')

await setTex(false)
// Typing, as nothing else looks for TeX again.
await page.getByRole('radio', { name: 'Source and PDF' }).or(page.getByRole('button', { name: 'Source and PDF' })).first().click()
await page.locator('.latex-editor .cm-content').click()
await page.keyboard.type('x')
check('removed while the document is open, the next compile notices', (await says('TeX isn’t installed.')) && (await install.isVisible()))
check('and the last PDF stays', !(await page.getByText('LaTeX needs TeX to make the PDF.').isVisible()))

await page.keyboard.press('Control+,')
const section = page.locator('.settings-section', { has: page.getByRole('heading', { name: 'LaTeX', exact: true }) })
await section.getByRole('button', { name: 'Install TeX…' }).waitFor()
check('General offers it too', true)
if (process.env.SHOT_MISSING) await section.screenshot({ path: process.env.SHOT_MISSING })

// A system where Writan can't install TeX (src-tauri/src/tex.rs `installer`): the command, and no button that would fail.
await page.evaluate(() => (window.__texSystem = { canInstall: false, installCommand: 'sudo pacman -S texlive' }))
await page.evaluate(() => window.dispatchEvent(new Event('focus')))
await section.getByText('Needs TeX.', { exact: false }).waitFor()
await section.getByRole('button', { name: 'Install TeX…' }).click()
const offer = dialog('Install TeX for LaTeX documents?')
await offer.getByText('sudo pacman -S texlive').waitFor()
check('without apt, it shows the command instead', (await offer.locator('.tex-install-choice').count()) === 0 && (await offer.getByRole('button', { name: 'Copy command' }).isVisible()))
await setTex(true)
await page.evaluate(() => window.dispatchEvent(new Event('focus')))
await offer.waitFor({ state: 'detached' })
check('and closes once TeX is there', true)
await section.getByText('Compiles with Fake TeX.').waitFor()
check('and stops once it’s back', (await section.getByRole('button', { name: 'Install TeX…' }).count()) === 0)
if (process.env.SHOT) await section.screenshot({ path: process.env.SHOT })

const toggle = page.getByRole('switch', { name: 'Write LaTeX' })
await toggle.click()
await page.getByRole('button', { name: 'Close Tab' }).click()
await page.getByRole('checkbox').first().waitFor()
await page.getByRole('checkbox').first().check()
await page.getByRole('button', { name: /turn off/i }).last().click()
check('turning it off closes its tabs', !(await settled(kinds, (k) => !k.includes('latex'))).includes('latex'))
check('and stays off', await settled(async () => !(await saved()), Boolean))
check('and removes TeX when asked to', !(await page.evaluate(() => window.__tex)))
check('its settings go with it', (await page.getByText('Update the PDF after you stop typing for').count()) === 0)
check('Settings has no Plugins page', (await page.getByText('Plugins', { exact: true }).count()) === 0)
await done(browser, logs)
