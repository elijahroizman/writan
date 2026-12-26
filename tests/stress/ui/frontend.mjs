// A changed frontend (src-tauri/src/frontend.rs, src/lib/frontend.ts): Settings › Appearance ›
// Interface loads a built folder and goes back to Writan's own, reloading the window each time, and
// the app's frontend-reload event reloads it too. An agent's set_app_frontend asks the person in the
// app's own dialog first. Serving the folder is the app's, so the stand-in for it here only records
// what the page asked.
import { launch, start, check, done, shot } from './harness.mjs'

const INTERFACES = '/home/probe/Application Support/interfaces'
const BUILD = `${INTERFACES}/writan-ui/dist-frontend`
const init = ({ build, interfacesDir }) => {
  const state = JSON.parse(sessionStorage.getItem('frontend-test') ?? 'null') ?? { loads: 0, calls: [], inUse: false, folder: null }
  state.loads++
  const save = () => sessionStorage.setItem('frontend-test', JSON.stringify(state))
  save()
  window.__frontendTest = state
  const real = window.__TAURI_INTERNALS__.invoke
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    if (cmd === 'plugin:dialog|open' && args?.options?.directory) {
      state.startedIn = args.options.defaultPath
      save()
      return build
    }
    if (!cmd.startsWith('frontend_')) return real(cmd, args, opts)
    state.calls.push(args?.folder ? `${cmd} ${args.folder}` : cmd)
    if (cmd === 'frontend_use') Object.assign(state, { inUse: true, folder: args.folder })
    if (cmd === 'frontend_default') state.inUse = false
    save()
    if (cmd === 'frontend_status') return { version: '1.1.0', inUse: state.inUse, folder: state.folder, interfacesDir, waiting: false, note: null, errors: [] }
    return null
  }
}
const { browser, page, logs } = await launch({ viewport: { width: 1200, height: 860 } })
await page.addInitScript(init, { build: BUILD, interfacesDir: INTERFACES })
const state = () => page.evaluate(() => window.__frontendTest)
const reloaded = async (loads) => {
  await page.waitForFunction((n) => window.__frontendTest?.loads > n, loads, { timeout: 10000 })
  await page.waitForFunction(() => window.__workspace, null, { timeout: 15000 })
}

try {
  await start(page)
  let loads = (await state()).loads
  // An agent's request asks the person first, in the app's own dialog. Cancel loads nothing. A
  // theme's CSS, which an agent can set, is off while the question is open.
  const probe = 'outline: 3px solid rgb(1, 2, 3)'
  const theme = { id: 'probe', name: 'Probe', accent: '#ff00aa', light: '#ddeeff', dark: '#102030', custom: true, css: `.titlebar, .dialog button { ${probe} }` }
  await page.evaluate((t) => localStorage.setItem('workspace.appearance', JSON.stringify({ v: 2, light: t.id, dark: t.id, custom: [t] })), theme)
  await page.reload()
  await page.waitForFunction(() => window.__workspace, null, { timeout: 15000 })
  const outlined = (selector) => page.locator(selector).first().evaluate((el) => getComputedStyle(el).outlineColor === 'rgb(1, 2, 3)')
  await page.waitForFunction(() => getComputedStyle(document.querySelector('.titlebar')).outlineColor === 'rgb(1, 2, 3)', null, { timeout: 5000 })
  const agentSet = () =>
    page.evaluate(async (folder) => {
      const { runFrontendTool } = await window.__loadFrontendAgentTestApi()
      return runFrontendTool('set_app_frontend', { folder }, true, 'Codex').then(
        (a) => a.text,
        (e) => `error: ${e.message}`,
      )
    }, BUILD)
  const calls = (await state()).calls.length
  let answer = agentSet()
  const dialog = page.getByRole('alertdialog')
  await dialog.waitFor()
  const dialogText = (await dialog.textContent()) ?? ''
  check('an agent’s request asks in the app’s dialog, naming the agent', dialogText.includes('Let Codex change Writan’s interface?'), dialogText)
  const lines = await dialog.locator('p').evaluate((p) => Math.round(p.getBoundingClientRect().height / parseFloat(getComputedStyle(p).lineHeight)))
  check('with a one-line message', lines === 1, `${lines} lines`)
  check('after checking the build', (await state()).calls.slice(calls).includes(`frontend_check ${BUILD}`), JSON.stringify((await state()).calls))
  check('with the theme’s CSS off', !(await outlined('.dialog button')) && !(await outlined('.titlebar')))
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/frontend-agent-ask.png`)
  await page.keyboard.press('Enter')
  check('Enter cancels it', /chose not/.test(await answer), await answer)
  await page.waitForFunction(() => getComputedStyle(document.querySelector('.titlebar')).outlineColor === 'rgb(1, 2, 3)', null, { timeout: 5000 }).catch(() => {})
  check('which comes back after', await outlined('.titlebar'))
  check('and nothing loads', !(await state()).calls.slice(calls).some((c) => c.startsWith('frontend_use')), JSON.stringify((await state()).calls))

  loads = (await state()).loads
  answer = agentSet()
  await dialog.getByRole('button', { name: 'Allow' }).click()
  check('Allow tells the agent', /allowed it/.test(await answer), await answer)
  await reloaded(loads)
  check('and loads the build', (await state()).calls.slice(calls).includes(`frontend_use ${BUILD}`), JSON.stringify((await state()).calls))

  const guide = await page.evaluate(async () => {
    const { runFrontendTool } = await window.__loadFrontendAgentTestApi()
    return (await runFrontendTool('read_app_frontend', { guide: true }, true, 'Codex')).text
  })
  check('the guide puts an interface in the interfaces folder, quoted for its space', guide.includes(`cd "${INTERFACES}/<name>"`) && guide.includes(`"${INTERFACES}/<name>/dist-frontend"`), guide)

  // Settings goes back to the default, and Load… starts in the interfaces folder.
  const section = page.locator('.settings section', { has: page.getByRole('heading', { name: 'Interface', exact: true }) })
  const openSettings = async () => {
    // A page that has just reloaded may not hear the shortcut yet.
    await page.waitForSelector('.app')
    for (let i = 0; i < 5 && !(await page.locator('.settings').count()); i++) {
      await page.keyboard.press('Control+,')
      await page.waitForSelector('.settings', { timeout: 2000 }).catch(() => {})
    }
    await page.locator('.settings').getByText('Appearance', { exact: true }).first().click()
    await section.waitFor()
    return (await section.getByRole('button').allTextContents()).map((b) => b.trim()).join('|')
  }
  let buttons = await openSettings()
  check('a changed interface offers Use default and Load…', buttons === 'Use default|Load…', buttons)
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/frontend-settings-changed.png`, section)
  loads = (await state()).loads
  await section.getByRole('button', { name: 'Use default' }).click()
  await reloaded(loads)
  buttons = await openSettings()
  check('the default offers only Load…', buttons === 'Load…', buttons)
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/frontend-settings.png`, section)
  loads = (await state()).loads
  await section.getByRole('button', { name: 'Load…' }).click()
  await reloaded(loads)
  check('Load… starts in the interfaces folder and loads the pick', (await state()).startedIn === INTERFACES && (await state()).inUse, JSON.stringify(await state()))
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
