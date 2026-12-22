// A save that fails or conflicts never loses anything (src/lib/autosave.ts, `saveOver` in
// src/state/workspace.ts): a failed autosave tries again, later each time, and at once when asked
// or back online; a file changed outside Writan is left alone until the person picks Compare,
// Keep both, Replace or Cancel. Local files and files on another computer go the same way.
// The backend here checks digests and keeps versions like src-tauri/src/files.rs.
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'
import { launch, start, open, tabs, check, done, shot } from './harness.mjs'

const DOCX = fileURLToPath(new URL('../samples/table-content-controls.docx', import.meta.url))
const init = () => {
  localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: true, delay: 1, kinds: {} }, history: false }))
  const fake = window.__fake
  const real = window.__TAURI_INTERNALS__.invoke
  const hex = async (bytes) => [...new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))].map((b) => b.toString(16).padStart(2, '0')).join('')
  const put = (path, bytes) => {
    bytes.mtime = ++fake.clock
    fake.files.set(path, bytes)
  }
  Object.assign(fake, {
    attempts: [],
    kept: [],
    failKeep: null,
    // Something else changes the file just before the next write that would keep it.
    raceWith: null,
    // The next write reaches the file, but its answer is lost.
    loseAnswer: false,
    // The next write finds the file touched but not changed (another stamp, the same bytes).
    touched: false,
    put: (path, text) => put(path, new TextEncoder().encode(text)),
    text: (path) => (fake.files.has(path) ? new TextDecoder().decode(fake.files.get(path)) : null),
  })
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    if (cmd === 'write_file_supports_cas') return true
    if (cmd !== 'write_file') return real(cmd, args, opts)
    const h = opts.headers
    const path = decodeURIComponent(h['x-path'])
    fake.attempts.push({ path, at: Date.now(), expected: h['x-expected-sha256'], keep: !!h['x-keep-current'], noClobber: !!h['x-no-clobber'], failed: !!fake.failWrite })
    if (fake.failWrite) throw fake.failWrite
    if (h['x-keep-current'] && path.startsWith('remote:')) throw 'Writan can’t keep the other version on that computer yet, so nothing was replaced.'
    if (h['x-keep-current'] && fake.raceWith) {
      fake.put(path, fake.raceWith)
      fake.raceWith = null
    }
    const current = fake.files.get(path)
    if (fake.touched) {
      fake.touched = false
      throw '__WRITAN_CONFLICT__'
    }
    if (h['x-no-clobber'] && current) throw 'Choose a new file name for the OCR copy.'
    if (h['x-expected-sha256'] && (!current || (await hex(current)) !== h['x-expected-sha256'])) throw '__WRITAN_CONFLICT__'
    if (h['x-keep-current']) {
      if (fake.failKeep) throw `Couldn't keep the version that's there now, so nothing was replaced: ${fake.failKeep}`
      fake.kept.push(fake.text(path))
    }
    const bytes = new Uint8Array(args)
    put(path, bytes)
    if (fake.loseAnswer) {
      fake.loseAnswer = false
      throw 'The connection was lost.'
    }
    return hex(bytes)
  }
}

const { browser, page, logs } = await launch({ init, viewport: { width: 1280, height: 800 } })
const picture = (name, target) => (process.env.SHOTS ? shot(page, join(process.env.SHOTS, `${name}.png`), target) : null)
const fake = (fn, arg) => page.evaluate(([f, a]) => new Function('f', 'a', `return (${f})(f, a)`)(window.__fake, a), [fn.toString(), arg])
const put = (path, text) => fake((f, [p, t]) => f.put(p, t), [path, text])
const text = (path) => fake((f, p) => f.text(p), path)
const attempts = () => fake((f) => f.attempts)
const waitAttempts = (n, timeout = 12_000) => page.waitForFunction((n) => window.__fake.attempts.length >= n, n, { timeout })
const activeTab = () => page.evaluate(() => {
  const { tabs, activeId } = window.__workspace.useWorkspace.getState()
  const t = tabs.find((t) => t.id === activeId)
  return { id: t.id, title: t.title, path: t.path, dirty: t.dirty }
})
const save = () => page.evaluate(() => window.__workspace.useWorkspace.getState().save())
const chip = page.locator('.autosave-chip')
const dialog = page.locator('.dialog')
const answer = (label) => dialog.getByRole('button', { name: label, exact: true }).click()
const waitClean = () => page.waitForFunction(() => {
  const { tabs, activeId } = window.__workspace.useWorkspace.getState()
  return tabs.find((t) => t.id === activeId)?.dirty === false
})
const type = async (words) => {
  await page.locator('.view[data-active=true] .cm-content').click()
  await page.keyboard.press('Control+End')
  await page.keyboard.insertText(words)
}
const openNote = async (path, words) => {
  await put(path, words)
  await open(page, path)
  await page.waitForFunction(() => {
    const w = window.__workspace
    const editor = w.getEditor(w.useWorkspace.getState().activeId)
    editor?.viewMode?.('write')
    return !!editor
  })
  await page.locator('.view[data-active=true] .cm-content').waitFor({ state: 'visible' })
}
const forget = () => fake((f) => { f.attempts.length = 0; f.kept.length = 0 })
/** Edits the note, then changes it elsewhere, and waits for autosave to notice. */
const conflict = async (path, mine, theirs) => {
  await put(path, theirs)
  await type(mine)
  await chip.filter({ hasText: 'Choose a version' }).waitFor()
}

try {
  await start(page)

  // ── Retrying
  const a = '/docs/a.md'
  await openNote(a, 'First.\n')
  await fake((f) => (f.failWrite = 'Couldn’t save “a.md”: the disk is away.'))
  await type('One.')
  await waitAttempts(3)
  const [first, second, third] = await attempts()
  check('a failed autosave tries again after about 2 seconds', second.at - first.at > 1900 && second.at - first.at < 4000, `${second.at - first.at} ms`)
  check('then after about 5', third.at - second.at > 4900 && third.at - second.at < 7500, `${third.at - second.at} ms`)
  await chip.filter({ hasText: 'Will try again' }).waitFor()
  await picture('autosave-retry', chip)

  await chip.click()
  check('clicking it says why', /disk is away\. Writan will keep trying/.test(await dialog.textContent()), await dialog.textContent())
  await picture('autosave-retry-dialog', dialog)
  await fake((f) => (f.failWrite = null))
  const asked = Date.now()
  await answer('Try now')
  await waitClean()
  check('Try now saves at once', Date.now() - asked < 3000 && (await text(a)).includes('One.'), `${Date.now() - asked} ms`)

  await forget()
  await fake((f) => (f.failWrite = 'The disk is away.'))
  await type(' Two.')
  await waitAttempts(2)
  const again = await attempts()
  check('a success starts the waits over', again[1].at - again[0].at < 4000, `${again[1].at - again[0].at} ms`)
  await fake((f) => (f.failWrite = null))
  const back = Date.now()
  await page.evaluate(() => window.dispatchEvent(new Event('online')))
  await waitClean()
  check('coming back online saves at once', Date.now() - back < 3000 && (await text(a)).includes('Two.'), `${Date.now() - back} ms`)

  await forget()
  await fake((f) => (f.failWrite = 'The disk is away.'))
  await type(' Three.')
  await waitAttempts(3)
  await fake((f) => (f.failWrite = null))
  const edited = Date.now()
  await type(' Four.')
  await waitClean()
  check('a new edit saves on the normal schedule, not the retry’s', Date.now() - edited < 6000 && (await text(a)).includes('Four.'), `${Date.now() - edited} ms`)

  await forget()
  await fake((f) => (f.failWrite = 'The disk is away.'))
  await type(' Five.')
  await waitAttempts(1)
  await chip.filter({ hasText: 'Will try again' }).waitFor()
  await fake((f) => (f.failWrite = null))
  check('Save works between tries', await save())
  await page.waitForTimeout(3000)
  check('and ends the retrying', (await attempts()).length === 2, JSON.stringify(await attempts()))

  await forget()
  await fake((f) => (f.loseAnswer = true))
  await type(' Six.')
  await waitClean()
  check('a save whose answer was lost isn’t taken for someone else’s change', (await dialog.count()) === 0 && (await text(a)).includes('Six.'), JSON.stringify(await attempts()))
  check('and isn’t written again', (await attempts()).length === 2, String((await attempts()).length))

  await fake((f) => (f.touched = true))
  await type(' Seven.')
  await waitClean()
  check('a file touched but not changed is no conflict', (await dialog.count()) === 0 && (await text(a)).includes('Seven.'))

  // ── A question about unsaved changes holds the retries
  for (const [what, ask] of [
    ['closing', () => page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab())],
    ['quitting', () => page.evaluate(() => window.__fake.emit('menu', 'quit'))],
  ]) {
    await forget()
    await fake((f) => (f.failWrite = 'The disk is away.'))
    await type(` Before ${what}.`)
    await waitAttempts(1)
    await ask()
    await dialog.filter({ hasText: 'save the changes' }).waitFor()
    await fake((f) => (f.failWrite = null))
    const before = (await attempts()).length
    await page.evaluate(() => window.dispatchEvent(new Event('online')))
    await page.waitForTimeout(6000)
    check(`nothing saves behind the question while ${what}`, (await attempts()).length === before && (await activeTab()).dirty, `${before} -> ${(await attempts()).length}`)
    await answer('Cancel')
    await waitClean()
    check(`Cancel lets the retry go on (${what})`, (await text(a)).includes(`Before ${what}.`))
  }

  // ── Conflicts
  await forget()
  await conflict(a, ' Mine.', 'Theirs.\n')
  const tried = (await attempts()).length
  await page.waitForTimeout(3500)
  await page.evaluate(() => window.dispatchEvent(new Event('online')))
  await page.waitForTimeout(500)
  check('a conflict is not tried again', (await attempts()).length === tried, `${tried} -> ${(await attempts()).length}`)
  check('and stays quiet, with both versions kept', (await dialog.count()) === 0 && (await text(a)) === 'Theirs.\n' && (await activeTab()).dirty)
  await picture('autosave-conflict', chip)

  await chip.click()
  await dialog.waitFor()
  check('its title bar button asks what to do', /“a” changed on disk/.test(await dialog.textContent()))
  check('the choices', (await dialog.getByRole('button').allTextContents()).join() === 'Replace,Cancel,Compare,Keep both', (await dialog.getByRole('button').allTextContents()).join())
  await picture('save-conflict-dialog', dialog)
  await answer('Cancel')
  check('Cancel changes nothing', (await text(a)) === 'Theirs.\n' && (await activeTab()).dirty)

  const mine = await activeTab()
  let job = save()
  await dialog.waitFor()
  await answer('Compare')
  check('Compare does not save', (await job) === false && (await text(a)) === 'Theirs.\n')
  const compared = await activeTab()
  check('it opens the other version as a tab with no file', compared.id !== mine.id && compared.title === 'a (on disk)' && compared.path === null, JSON.stringify(compared))
  await page.waitForFunction(() => document.querySelector('.view[data-active=true]')?.textContent.includes('Theirs.'))
  check('the tab stays unsaved', (await tabs(page)).find((t) => t.id === mine.id).dirty)
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), mine.id)

  job = save()
  await dialog.waitFor()
  await answer('Compare')
  await job
  check('comparing again reuses that tab', (await tabs(page)).length === 2, JSON.stringify(await tabs(page)))
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), mine.id)

  // Replace, while something changes the file yet again.
  await fake((f) => (f.raceWith = 'Theirs, later.\n'))
  job = save()
  await dialog.waitFor()
  await answer('Replace')
  await dialog.filter({ hasText: 'changed on disk again' }).waitFor()
  check('a file that changed again during Replace asks again', (await text(a)) === 'Theirs, later.\n' && (await fake((f) => f.kept.length)) === 0)
  await answer('Replace')
  check('Replace then saves', (await job) && (await text(a)).includes('Mine.') && !(await activeTab()).dirty)
  check('after keeping the version it replaced, with version history off', JSON.stringify(await fake((f) => f.kept)) === JSON.stringify(['Theirs, later.\n']))
  const replace = (await attempts()).at(-1)
  check('naming the version it was asked about', replace.keep && /^[0-9a-f]{64}$/.test(replace.expected), JSON.stringify(replace))

  // Keeping fails: nothing is replaced.
  await conflict(a, ' More.', 'Theirs again.\n')
  await fake((f) => (f.failKeep = 'disk full'))
  job = save()
  await dialog.waitFor()
  await answer('Replace')
  await dialog.filter({ hasText: 'nothing was replaced' }).waitFor()
  await answer('OK')
  check('Replace stops when the other version can’t be kept', (await job) === false && (await text(a)) === 'Theirs again.\n' && (await activeTab()).dirty)
  await fake((f) => (f.failKeep = null))

  // Keep both, with the first name taken, and a retry of autosave waiting behind the question.
  await put('/docs/a (my version).md', 'Someone’s.\n')
  await forget()
  await fake((f) => (f.failWrite = 'The disk is away.'))
  await type(' Retried.')
  await waitAttempts(1)
  await fake((f) => (f.failWrite = null))
  job = save()
  await dialog.waitFor()
  await page.waitForTimeout(3000)
  await answer('Keep both')
  check('Keep both saves', await job)
  const both = await activeTab()
  check('the tab becomes the new file, under a free name', both.id === mine.id && both.path === '/docs/a (my version 2).md' && both.title === 'a (my version 2)' && !both.dirty, JSON.stringify(both))
  check('every file is as it should be', (await text(a)) === 'Theirs again.\n' && (await text('/docs/a (my version).md')) === 'Someone’s.\n' && (await text(both.path)).includes('More.'))
  await page.waitForTimeout(500)
  check('the waiting retry doesn’t write over the original', (await text(a)) === 'Theirs again.\n' && !(await attempts()).slice(2).some((w) => w.path === a), JSON.stringify(await attempts()))
  await type(' Later.')
  await waitClean()
  check('autosave goes on in the new file', (await text(both.path)).includes('Later.') && (await text(a)) === 'Theirs again.\n')

  // Deleted outside.
  await fake((f, p) => { f.files.delete(p) }, both.path)
  await type(' Back.')
  await chip.filter({ hasText: 'Choose a version' }).waitFor()
  await chip.click()
  await dialog.filter({ hasText: 'isn’t there anymore' }).waitFor()
  await answer('Save')
  await waitClean()
  check('a deleted file is put back only when asked', (await text(both.path)).includes('Back.'))

  // ── Restoring a version
  const r = '/docs/r.md'
  const restore = () => page.evaluate(() => {
    const w = window.__workspace.useWorkspace.getState()
    return w.restoreVersion(w.activeId, new TextEncoder().encode('Restored.\n'), 'Restored')
  })
  await openNote(r, 'Start.\n')
  await conflict(r, 'Mine.', 'Theirs.\n')
  job = restore()
  await dialog.waitFor()
  await answer('Keep both')
  check('restoring stops when saving first moved the tab to a new file', (await job) === false && (await text(r)) === 'Theirs.\n' && (await text('/docs/r (my version).md')).includes('Mine.'), await text(r))
  await put('/docs/r (my version).md', 'Changed here too.\n')
  job = restore()
  await dialog.waitFor()
  await answer('Cancel')
  check('restoring over a changed file asks', (await job) === false && (await text('/docs/r (my version).md')) === 'Changed here too.\n')
  job = restore()
  await dialog.waitFor()
  await answer('Replace')
  check('and keeps what it replaces', (await job) && (await text('/docs/r (my version).md')) === 'Restored.\n' && (await fake((f) => f.kept.at(-1))) === 'Changed here too.\n')

  // ── A file on another computer
  const far = 'remote:k3f9x2ab:/home/eli/notes.md'
  await openNote(far, 'There.\n')
  await forget()
  await fake((f) => (f.failWrite = 'bbb can’t be reached.'))
  await type('Here.')
  await waitAttempts(2)
  await fake((f) => (f.failWrite = null))
  await waitClean()
  check('a file on another computer is retried too', (await text(far)).includes('Here.'))
  await fake((f) => (f.loseAnswer = true))
  await type(' Lost.')
  await page.waitForFunction(() => !window.__fake.loseAnswer)
  await type(' Then more.')
  await waitClean()
  check('typing on after a lost answer is no conflict either', (await dialog.count()) === 0 && (await text(far)).includes('Then more.'))
  await conflict(far, ' Mine.', 'Changed there.\n')
  job = save()
  await dialog.waitFor()
  await answer('Replace')
  await dialog.filter({ hasText: 'nothing was replaced' }).waitFor()
  await answer('OK')
  check('Replace there stops while it can’t keep the other version', (await job) === false && (await text(far)) === 'Changed there.\n' && (await activeTab()).dirty)
  job = save()
  await dialog.waitFor()
  await answer('Keep both')
  check('Keep both works there', (await job) && (await activeTab()).path === 'remote:k3f9x2ab:/home/eli/notes (my version).md' && (await text(far)) === 'Changed there.\n')

  // ── Word documents compare in split view
  const word = '/docs/Report.docx'
  await page.evaluate(async ([from, to]) => {
    const f = window.__fake
    const bytes = new Uint8Array(await (await fetch(f.fsUrl(from))).arrayBuffer())
    f.files.set(to, bytes)
  }, [DOCX, word])
  await open(page, word)
  await page.waitForFunction(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId))
  const report = await activeTab()
  // Theirs is the same document with a trailing byte: another digest, and it still opens.
  await page.evaluate((p) => {
    const f = window.__fake
    const old = f.files.get(p)
    const next = new Uint8Array(old.length + 1)
    next.set(old)
    f.files.set(p, next)
    window.__workspace.useWorkspace.getState().markDirty(window.__workspace.useWorkspace.getState().activeId, true)
  }, word)
  await chip.filter({ hasText: 'Choose a version' }).waitFor()
  job = save()
  await dialog.waitFor()
  await answer('Compare')
  await job
  const split = await page.evaluate(() => {
    const w = window.__workspace.useWorkspace.getState()
    return { split: w.split, active: w.activeId, titles: w.split?.map((id) => w.tabs.find((t) => t.id === id).title) }
  })
  check('a Word document compares in split view, with your version in front', split.titles?.join() === 'Report,Report (on disk)' && split.active === report.id, JSON.stringify(split))
  if (process.env.SHOTS) await page.waitForTimeout(1500)
  await picture('compare-split')
} finally {
  await done(browser, logs)
}
