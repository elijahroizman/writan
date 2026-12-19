// The first run (src/components/Setup.tsx, src/state/setup.ts): four steps (welcome, a look, AI
// agents, last details), or three when no agent is installed. A new install sees it, a copy that finished the 0.x one sees the new one
// once, quitting before the end shows it again, Enter continues, nothing skips it (the last step
// asks about usage data), and finishing records the analytics choice, the update channel and an
// onboarding_finished event.
import assert from 'node:assert/strict'
import { check, done, launch, start } from './harness.mjs'

/** Before the app runs: what an earlier launch left, once per tab, and a stand-in for the agent
 * and analytics commands. The agents in `present` are installed. */
function setup(saved, files = {}, present = ['claude', 'codex']) {
  return [
    ({ saved, files, present }) => {
      const bridge = window.__TAURI_INTERNALS__
      const invoke = bridge.invoke
      window.sent = []
      window.agentFiles = files
      window.agentsPresent ??= present
      bridge.invoke = async (cmd, args, opts) => {
        if (cmd === 'analytics_send') {
          window.sent.push(...JSON.parse(JSON.stringify(args.events)))
          return null
        }
        if (cmd === 'agents_installed') {
          const has = window.agentFiles[args.agent] ?? {}
          return { mcp: !!has.mcp, present: window.agentsPresent.includes(args.agent) }
        }
        if (cmd === 'agents_install_mcp') {
          ;(window.agentFiles[args.agent] ??= {}).mcp = args.url
          return 'Added.'
        }
        if (cmd === 'agents_install_skill') {
          ;(window.agentFiles[args.agent] ??= {}).skill = true
          return 'Added.'
        }
        return invoke(cmd, args, opts)
      }
      window.__analyticsTest = { key: 'phc_test' }
      if (sessionStorage.getItem('onboarding-test')) return
      sessionStorage.setItem('onboarding-test', '1')
      localStorage.removeItem('workspace.setupDone')
      for (const [key, value] of Object.entries(saved)) localStorage.setItem(key, value)
    },
    { saved, files, present },
  ]
}

async function open(saved, files, present) {
  const { browser, page, logs } = await launch()
  // After the harness's own scripts, so the bridge is there to wrap.
  await page.addInitScript(...setup(saved, files, present))
  await start(page)
  return { browser, page, logs }
}

const dialog = (page) => page.getByRole('dialog', { name: /./ }).and(page.locator('.welcome'))
const step = (page) => page.locator('.welcome').getAttribute('data-step')
const stored = (page, key) => page.evaluate((k) => localStorage.getItem(k), key)
const next = (page) => page.getByRole('button', { name: 'Continue' }).click()

// A new install: it shows, Enter and Continue move through it, Back goes back, a look applies at
// once, and Start writing records the choices and the event.
{
  const { browser, page, logs } = await open({})
  try {
    await dialog(page).waitFor()
    check('a new install sees the onboarding', (await step(page)) === 'welcome')
    assert.equal(await stored(page, 'workspace.setupDone'), 'pending')
    check('the dialog is labelled by its step', (await page.getByRole('dialog', { name: 'Welcome to Writan' }).count()) === 1)
    await page.keyboard.press('Enter')
    check('Enter continues', (await step(page)) === 'look')

    check('no Skip', (await page.getByRole('button', { name: 'Skip' }).count()) === 0)
    check('the six themes, as in Settings', (await page.locator('.welcome .theme-card').count()) === 6)
    await page.locator('.welcome .theme-name', { hasText: 'Clay' }).click()
    const looks = JSON.parse((await stored(page, 'workspace.appearance')) ?? '{}')
    check('a theme applies at once', looks.light === 'clay' && looks.dark === 'clay', JSON.stringify(looks))
    await page.getByRole('radio', { name: 'Dark', exact: true }).click()
    check('Dark sets the appearance and keeps the theme', (await stored(page, 'workspace.themeMode')) === '"dark"' && JSON.parse(await stored(page, 'workspace.appearance')).dark === 'clay')
    await page.keyboard.press('Escape')
    check('Esc doesn’t skip it', (await step(page)) === 'look')
    await page.getByRole('button', { name: 'Back' }).click()
    check('Back goes back', (await step(page)) === 'welcome')
    await next(page)
    await next(page)
    check('AI agents comes third', (await step(page)) === 'agents')
    await next(page)
    check('the last details come last', (await step(page)) === 'details' && (await page.getByRole('button', { name: 'Skip' }).count()) === 0)

    const usage = page.getByRole('switch', { name: 'Help make Writan better' })
    const expected = await page.evaluate(() => window.__analytics.defaultAnalyticsOn())
    check('the usage switch starts at the default for this place', (await usage.getAttribute('aria-checked')) === String(expected))
    if (!expected) await usage.click()
    await page.getByRole('radio', { name: /Nightly/ }).check()
    await page.getByRole('button', { name: 'Start writing' }).click()
    await dialog(page).waitFor({ state: 'detached' })
    check('finishing stores the analytics choice', (await stored(page, 'workspace.analytics')) === 'true')
    check('finishing stores the update channel', (await stored(page, 'workspace.updateChannel')) === 'nightly')
    check('finishing stores the new version', (await stored(page, 'workspace.setupDone')) === '2')

    await page.evaluate(() => window.__analytics.flushAnalytics())
    const event = await page.evaluate(() => window.sent.find((e) => e.event === 'onboarding_finished')?.properties)
    check('onboarding_finished is sent', !!event, JSON.stringify(event))
    check(
      'it says what was seen and the channel picked',
      event?.steps_seen === 4 && event.steps_total === 4 && event.channel === 'nightly' && event.agents_connected === 0 && event.upgraded === false,
      JSON.stringify(event),
    )

    await page.reload()
    await page.waitForFunction(() => window.__workspace)
    await page.waitForTimeout(600)
    check('it doesn’t show again after finishing', (await page.locator('.welcome').count()) === 0)

    await page.keyboard.press('Control+,')
    await page.getByRole('button', { name: 'Show the tour again' }).click()
    await dialog(page).waitFor()
    check('Settings › General shows it again', (await step(page)) === 'welcome')
  } finally {
    await done(browser, logs)
  }
}

// A copy that finished the 0.x onboarding sees the new one once. Codex was set up before but
// agents were turned off since; Turn on brings them back, Connect adds Claude Code, and turning
// usage data off is stored too.
{
  const { browser, page, logs } = await open(
    { 'workspace.setupDone': '1', 'workspace.session': '{"paths":[],"active":null}', 'workspace.ai': JSON.stringify({ agents: false, token: 'test-token-0123456789', messages: true }) },
    { codex: { mcp: 'http://127.0.0.1:47800/mcp/old' } },
  )
  try {
    await dialog(page).waitFor()
    check('an upgrader with a finished 0.x setup sees it', (await step(page)) === 'welcome')
    await next(page)
    await next(page)
    const codex = page.locator('.welcome-agent', { hasText: 'Codex' })
    await codex.getByRole('button', { name: 'Turn on agents for Codex' }).waitFor()
    check('set up but turned off: says so, and offers Turn on, not Connected', (await codex.getByText('Connected').count()) === 0 && (await codex.getByText('agents are turned off').count()) === 1)
    // As if agents had started: the browser has no MCP server of its own.
    await page.evaluate(() => window.__ai.useAgentsStatus.setState({ state: 'on', local: 'http://127.0.0.1:47800/mcp', message: null }))
    await codex.getByRole('button', { name: 'Turn on agents for Codex' }).click()
    await codex.getByText('Connected').waitFor()
    check('Turn on turns agents back on', (await page.evaluate(() => window.__ai.useAi.getState().agents)) === true)
    // Turning agents on tries to start the server, which a browser hasn't got: stand in again.
    await page.waitForTimeout(300)
    await page.evaluate(() => window.__ai.useAgentsStatus.setState({ state: 'on', local: 'http://127.0.0.1:47800/mcp', message: null }))
    await page.getByRole('button', { name: 'Connect Claude Code' }).click()
    await page.locator('.welcome-agent', { hasText: 'Claude Code' }).getByText('Connected').waitFor()
    check('Connect adds the same MCP address every agent has', (await page.evaluate(() => window.agentFiles.claude?.mcp)) === 'http://127.0.0.1:47800/mcp')
    check('Connect adds no skill', (await page.evaluate(() => window.agentFiles.claude?.skill)) === undefined)
    check('only the agents installed here are listed', (await page.locator('.welcome-agent').count()) === 2)

    await next(page)
    const usage = page.getByRole('switch', { name: 'Help make Writan better' })
    if ((await usage.getAttribute('aria-checked')) === 'true') await usage.click()
    await page.getByRole('radio', { name: /Stable/ }).check()
    await page.getByRole('button', { name: 'Start writing' }).click()
    await dialog(page).waitFor({ state: 'detached' })
    check('turning usage data off is stored', (await stored(page, 'workspace.analytics')) === 'false')
    check('Stable is stored', (await stored(page, 'workspace.updateChannel')) === 'stable')
    await page.evaluate(() => window.__analytics.flushAnalytics())
    check('with usage data off, nothing is sent', (await page.evaluate(() => window.sent.length)) === 0)

    await page.reload()
    await page.waitForFunction(() => window.__workspace)
    await page.waitForTimeout(600)
    check('the upgrader sees it once', (await page.locator('.welcome').count()) === 0)
  } finally {
    await done(browser, logs)
  }
}

// With no agent installed there's no AI agents step. One installed while it's open shows up when
// the window comes back to the front.
{
  const { browser, page, logs } = await open({}, {}, [])
  try {
    await dialog(page).waitFor()
    await page.waitForTimeout(300)
    check('three steps', (await page.locator('.welcome .step-dots button').count()) === 3)
    await next(page)
    await next(page)
    check('no AI agents step: the last details come third', (await step(page)) === 'details')
    await page.getByRole('button', { name: 'Back' }).click()
    await page.evaluate(() => {
      window.agentsPresent = ['codex']
      window.dispatchEvent(new Event('focus'))
    })
    await page.locator('.welcome .step-dots button').nth(3).waitFor()
    check('an agent installed meanwhile brings the step back', (await step(page)) === 'look')
    await next(page)
    check('it lists just that agent', (await step(page)) === 'agents' && (await page.locator('.welcome-agent').count()) === 1 && (await page.locator('.welcome-agent', { hasText: 'Codex' }).count()) === 1)
    const focus = (present) =>
      page.evaluate((present) => {
        window.agentsPresent = present
        window.dispatchEvent(new Event('focus'))
      }, present)
    await focus([])
    await page.locator('.welcome[data-step="details"]').waitFor()
    check('when its last agent goes, the agents step moves on to the last details', (await page.locator('.welcome .step-dots button').count()) === 3)
    await focus(['codex'])
    await page.locator('.welcome .step-dots button').nth(3).waitFor()
    check('and stays there when an agent comes back', (await step(page)) === 'details')
  } finally {
    await done(browser, logs)
  }
}

// Quitting halfway shows it again on the next launch.
{
  const { browser, page, logs } = await open({ 'workspace.setupDone': '1', 'workspace.analytics': 'true' })
  try {
    await dialog(page).waitFor()
    await next(page)
    await page.reload()
    await page.waitForFunction(() => window.__workspace)
    await dialog(page).waitFor()
    check('quitting halfway shows it again', (await step(page)) === 'welcome')
  } finally {
    await done(browser, logs)
  }
}
