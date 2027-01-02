// The switches in Settings › AI agents (src/state/ai.ts): what's on at first, that choosing a provider
// turns on nothing, and that the main switch hides the rest and brings back what was chosen. That a
// feature that's off sends nothing is in auto-title.mjs and agents-ask.mjs. SHOTS=dir saves screenshots.
import { launch, start, check, done, shot } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({
  tauri: false,
  init: () => {
    window.__connected = []
    window.__askNative = {
      listen: async () => {},
      invoke: async (cmd, args) => {
        if (cmd === 'agents_installed') return { mcp: false, present: true }
        if (cmd === 'agents_install_mcp') return void window.__connected.push(args.agent)
        throw new Error(`unexpected ${cmd}`)
      },
    }
    // As the app has it at first: a browser has agents off until they're turned on.
    if (!localStorage.getItem('workspace.ai')) localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
  },
})
const toggle = (name) => page.getByRole('switch', { name, exact: true })
const isOn = async (name) => (await toggle(name).getAttribute('aria-checked')) === 'true'
const FEATURES = ['Let agents into your documents', 'Ask at the caret', 'Name new documents']
/** Which features are on, by their switches, such as `110`. Needs the agents' server to look up. */
const features = async () => (await Promise.all(FEATURES.map(isOn))).map(Number).join('')
/** As if the MCP server had started: a browser has none of its own. */
const serve = () => page.evaluate(() => window.__ai.useAgentsStatus.setState({ state: 'on', local: 'http://127.0.0.1:47815/mcp', message: null }))
const settings = async () => {
  await page.evaluate(() => window.__ask.settings(true))
  await toggle('Use AI').waitFor()
  await serve()
}
const choose = async (label) => {
  await page.getByRole('button', { name: /^(Choose a provider|Provider: )/ }).click()
  await page.getByRole('menuitemcheckbox', { name: label, exact: true }).click()
}
const theme = (mode) => page.evaluate((m) => window.__workspace.useWorkspace.getState().setThemeMode(m), mode)
const picture = async (name) => {
  if (!shots) return
  for (const mode of ['light', 'dark']) {
    await theme(mode)
    await page.waitForTimeout(300)
    await shot(page, `${shots}/${name}-${mode}.png`)
  }
}

try {
  await start(page)
  await settings()
  check('AI is on at first', await isOn('Use AI'))
  check('with agents and Ask at the caret, but not naming', (await features()) === '110', await features())
  await choose('Claude Code')
  check('choosing a provider turns on nothing', (await features()) === '110', await features())
  await picture('ai-on')

  await toggle('Name new documents').click()
  await toggle('Ask at the caret').click()
  await choose('Grok Build')
  check('with Ask off, choosing one doesn’t connect it', (await page.evaluate(() => window.__connected.length)) === 0)
  await toggle('Use AI').click()
  await page.waitForFunction(() => !window.__ai.useAi.getState().on)
  check('the main switch hides the others', (await page.getByRole('switch').count()) === 1 && (await page.getByRole('button', { name: /^Provider: / }).count()) === 0)
  check('and turns every feature off', await page.evaluate(() => (({ agents, ask, naming }) => !agents && !ask && !naming)(window.__ai.useAi.getState())))
  await picture('ai-off')

  await page.reload()
  await start(page)
  await settings()
  check('it stays off after a restart', !(await isOn('Use AI')) && (await page.getByRole('switch').count()) === 1)
  await toggle('Use AI').click()
  await serve()
  check('turning it on brings back what was chosen', (await features()) === '101', await features())

  await toggle('Ask at the caret').click()
  await toggle('Let agents into your documents').click()
  check('without agents, Ask at the caret is off and can’t be turned on', !(await isOn('Ask at the caret')) && (await toggle('Ask at the caret').isDisabled()))
  await picture('agents-off')
  await toggle('Let agents into your documents').click()
  await serve()
  check('and with them it’s as it was', (await features()) === '111', await features())
  await page.setViewportSize({ width: 640, height: 480 })
  check('nothing is cut off in a small window', await page.evaluate(() => [...document.querySelectorAll('.settings-label, .settings-hint')].every((el) => el.scrollWidth <= el.clientWidth + 1)))
  await picture('small')
} catch (err) {
  check('ran to the end', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
