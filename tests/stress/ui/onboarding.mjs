// The first run (src/components/Setup.tsx, src/state/setup.ts): four steps (welcome, a look, AI
// agents, last details). A new install sees it, a copy that finished the 0.x one sees the new one
// once, quitting before the end shows it again, Enter continues, nothing skips it (the last step
// asks about usage data), and finishing records the analytics choice, the update channel and an
// onboarding_finished event.
import assert from 'node:assert/strict'
import { check, done, launch, start } from './harness.mjs'

/** Before the app runs: what an earlier launch left, once per tab, and a stand-in for the agent
 * and analytics commands. */
function setup(saved, files = {}) {
  return [
    ({ saved, files }) => {
      const bridge = window.__TAURI_INTERNALS__
      const invoke = bridge.invoke
      window.sent = []
      window.agentFiles = files
      bridge.invoke = async (cmd, args, opts) => {
        if (cmd === 'analytics_send') {
          window.sent.push(...JSON.parse(JSON.stringify(args.events)))
          return null
        }
        if (cmd === 'agents_installed') {
          // A test can hold the check back, as a slow disk or a busy sync would.
          while (window.holdInstalled) await new Promise((resolve) => setTimeout(resolve, 20))
          const has = window.agentFiles[args.agent] ?? {}
          return { mcp: !!has.mcp, skill: !!has.skill, present: args.agent === 'claude' || args.agent === 'codex', stale: !!has.stale, custom: !!has.custom }
        }
        if (cmd === 'agents_install_mcp' || cmd === 'agents_install_skill') {
          if (window.failInstall) throw window.failInstall
          const what = cmd === 'agents_install_mcp' ? 'mcp' : 'skill'
          const files = (window.agentFiles[args.agent] ??= {})
          files[what] = what === 'mcp' ? args.url : true
          if (what === 'mcp') files.stale = files.custom = false
          return 'Added.'
        }
        if (cmd === 'agents_remove') {
          delete window.agentFiles[args.agent]
          return 'Removed its MCP server and skill.'
        }
        return invoke(cmd, args, opts)
      }
      window.__analyticsTest = { key: 'phc_test' }
      if (sessionStorage.getItem('onboarding-test')) return
      sessionStorage.setItem('onboarding-test', '1')
      localStorage.removeItem('workspace.setupDone')
      for (const [key, value] of Object.entries(saved)) localStorage.setItem(key, value)
    },
    { saved, files },
  ]
}

async function open(saved, files) {
  const { browser, page, logs } = await launch()
  // After the harness's own scripts, so the bridge is there to wrap.
  await page.addInitScript(...setup(saved, files))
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
    { codex: { mcp: 'http://127.0.0.1:47800/mcp/old', skill: true } },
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
    await page.evaluate(() => window.__ai.useAgentsStatus.setState({ state: 'on', local: 'http://127.0.0.1:47800/mcp/test', network: [], message: null }))
    await codex.getByRole('button', { name: 'Turn on agents for Codex' }).click()
    // Turning agents on tries to start the server, which a browser hasn't got: stand in again. Until
    // then agents are starting or can't connect, so Codex isn't called Connected yet.
    await page.waitForTimeout(300)
    await page.evaluate(() => window.__ai.useAgentsStatus.setState({ state: 'on', local: 'http://127.0.0.1:47800/mcp/test', network: [], message: null }))
    await codex.getByText('Connected').waitFor()
    check('Turn on turns agents back on', (await page.evaluate(() => window.__ai.useAi.getState().agents)) === true)
    await page.getByRole('button', { name: 'Connect Claude Code' }).click()
    await page.locator('.welcome-agent', { hasText: 'Claude Code' }).getByText('Connected').waitFor()
    check('Connect adds the MCP server with the agent in its address', (await page.evaluate(() => window.agentFiles.claude?.mcp)) === 'http://127.0.0.1:47800/mcp/test?agent=claude')
    check('every agent is listed', (await page.locator('.welcome-agent').count()) === 6)
    check('the ones not found here say so', (await page.locator('.welcome-agent', { hasText: 'Not installed' }).count()) === 4)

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

// The agents step after agents_sync (src/collab/agents/status.ts): an agent whose address the sync
// is still fixing shows it's busy, a failure shows even when Claude Code's server is gone, Connect
// clears a whole-sync error for that agent only, and a server set up by hand isn't called Connected.
{
  const local = 'http://127.0.0.1:47800/mcp/test'
  const { browser, page, logs } = await open(
    { 'workspace.ai': JSON.stringify({ agents: true, token: 'test-token-0123456789', messages: true }) },
    { codex: { mcp: 'http://127.0.0.1:47800/mcp/old?agent=codex', skill: true, stale: true }, claude: { skill: true }, pi: { mcp: 'node writan.js', skill: true, custom: true } },
  )
  const status = (sync) => page.evaluate(([local, sync]) => window.__ai.useAgentsStatus.setState({ state: 'on', local, network: [], message: null, sync: { running: false, failed: {}, error: null, repaired: [], ...sync } }), [local, sync])
  try {
    await dialog(page).waitFor()
    await next(page)
    await next(page)
    // Starting agents fails in a browser; stand in once it has.
    await page.waitForTimeout(600)
    const row = (name) => page.locator('.welcome-agent', { hasText: name })
    const codex = row('Codex')
    await status({ running: true })
    await codex.getByRole('status', { name: 'Updating Codex' }).waitFor()
    check('while the sync runs, an agent it is updating shows it is busy, not Connect', (await codex.getByRole('button').count()) === 0)

    await status({ failed: { claude: 'Claude Code’s command didn’t work.' } })
    await codex.getByText('old address').waitFor()
    check('after the sync, an old address offers Connect', (await codex.getByRole('button', { name: 'Connect Codex' }).count()) === 1)
    check('a failed Claude Code sync shows even with its server gone', (await row('Claude Code').getByText('command didn’t work').count()) === 1)

    await status({ error: 'No home folder.' })
    await codex.getByText('No home folder.').waitFor()
    await codex.getByRole('button', { name: 'Connect Codex' }).click()
    await codex.getByText('Connected').waitFor()
    check('Connect clears the whole-sync error for that agent', (await codex.getByText('No home folder.').count()) === 0)
    check('the error stays on the other agents with a server', (await row('Pi').getByText('No home folder.').count()) === 1)

    await status({})
    await row('Pi').getByText('Set up by hand').waitFor()
    check('a server set up by hand is not called Connected', (await row('Pi').getByText('Connected').count()) === 0)

    // Agents move to a new address and its sync starts. Until the check against that address comes
    // back, Codex, set up for the old one, shows it's busy rather than Connected or Connect.
    await page.evaluate(() => (window.holdInstalled = true))
    await page.evaluate((local) => window.__ai.useAgentsStatus.setState({ state: 'on', local, sync: { running: true, failed: {}, error: null, repaired: [] } }), 'http://127.0.0.1:47801/mcp/test')
    await codex.getByRole('status', { name: 'Updating Codex' }).waitFor()
    check('while the check for a new address is pending during the sync, an agent shows it is busy', (await codex.getByRole('button').count()) === 0 && (await codex.getByText('Connected').count()) === 0)
    // The sync ends before that check comes back. What Writan knew is about the old address, so
    // Codex stays busy: no Connected from the old check, and no Connect.
    await page.evaluate(() => {
      const s = window.__ai.useAgentsStatus.getState()
      window.__ai.useAgentsStatus.setState({ sync: { ...s.sync, running: false } })
    })
    await page.waitForTimeout(300)
    check(
      'after the sync, an agent stays busy until the check for the new address comes back',
      (await codex.getByRole('status', { name: 'Updating Codex' }).count()) === 1 && (await codex.getByRole('button').count()) === 0 && (await codex.getByText('Connected').count()) === 0,
    )
    await page.evaluate(() => (window.holdInstalled = false))
    await codex.getByText('Connected').waitFor()
    check('once that check comes back, the agent shows what it found', (await codex.getByRole('status', { name: 'Updating Codex' }).count()) === 0)

    // Agents start again. Codex already has the current address, but the sync may still fail to
    // write its skill, so its check coming back during the sync doesn't make it Connected.
    await page.evaluate((local) => window.__ai.useAgentsStatus.setState({ state: 'on', local, sync: { run: 2, running: true, failed: {}, error: null, repaired: [] } }), 'http://127.0.0.1:47801/mcp/test')
    await codex.getByRole('status', { name: 'Updating Codex' }).waitFor()
    await page.waitForTimeout(300)
    check(
      'while the sync runs, an agent whose check is back still shows only that it is busy',
      (await codex.getByRole('status', { name: 'Updating Codex' }).count()) === 1 && (await codex.getByRole('button').count()) === 0 && (await codex.getByText('Connected').count()) === 0,
    )
    await page.evaluate(() => {
      const s = window.__ai.useAgentsStatus.getState()
      window.__ai.useAgentsStatus.setState({ sync: { ...s.sync, running: false, failed: { codex: 'Couldn’t write SKILL.md' } } })
    })
    await codex.getByText('Couldn’t write SKILL.md').waitFor()
    check('a sync that failed to write the skill shows why, not Connected', (await codex.getByText('Connected').count()) === 0 && (await codex.getByRole('button', { name: 'Connect Codex' }).count()) === 1)

    // The bridge fails while agents are still turned on: a set-up agent shows why, not Connected.
    await page.evaluate(() => window.__ai.useAgentsStatus.setState({ state: 'error', message: 'Agents can’t reach Writan any more: closed', sync: { run: 2, running: false, failed: {}, error: null, repaired: [] } }))
    await codex.getByText('can’t reach Writan any more').waitFor()
    check('when agents can’t reach Writan, an agent set up here shows the error, not Connected', (await codex.getByText('Connected').count()) === 0 && (await page.evaluate(() => window.__ai.useAi.getState().agents)) === true)
  } finally {
    await done(browser, logs)
  }
}

// Codex and Pi read one skill file: a Codex Connect that rewrites it clears Pi's failure to write it,
// once Pi's check is back, and leaves Hermes's own. A bridge error shows over an older Connect
// error. In Settings, Remove waits for a check asked after it before showing anything.
{
  const local = 'http://127.0.0.1:47800/mcp/test'
  const at = (id) => `${local}?agent=${id}`
  const { browser, page, logs } = await open(
    { 'workspace.ai': JSON.stringify({ agents: true, token: 'test-token-0123456789', messages: true }) },
    { codex: { mcp: at('codex'), skill: true }, pi: { mcp: at('pi'), skill: true }, hermes: { mcp: at('hermes'), skill: true } },
  )
  const shared = 'Couldn’t write ~/.agents/skills/writan/SKILL.md'
  const own = 'Couldn’t write ~/.hermes/skills/writan/SKILL.md'
  const status = (more) =>
    page.evaluate(([local, more]) => window.__ai.useAgentsStatus.setState({ state: 'on', local, network: [], message: null, sync: { run: 1, running: false, failed: {}, error: null, repaired: [], recheck: {}, ...more } }), [local, more])
  try {
    await dialog(page).waitFor()
    await next(page)
    await next(page)
    await page.waitForTimeout(600)
    const row = (name) => page.locator('.welcome-agent', { hasText: name })
    await status({ failed: { codex: shared, pi: shared, hermes: own } })
    await row('Pi').getByText(shared).waitFor()
    await row('Codex').getByRole('button', { name: 'Connect Codex' }).click()
    await row('Codex').getByText('Connected').waitFor()
    await row('Pi').getByText('Connected').waitFor()
    check('a Connect that rewrote the skill Codex and Pi share clears Pi’s failure to write it', (await row('Pi').getByText(shared).count()) === 0)
    await page.waitForTimeout(300)
    check('an agent with its own skill file keeps its failure', (await row('Hermes Agent').getByText(own).count()) === 1 && (await row('Hermes Agent').getByText('Connected').count()) === 0)

    await page.evaluate(() => (window.failInstall = 'Couldn’t write ~/.hermes/config.yaml'))
    await row('Hermes Agent').getByRole('button', { name: 'Connect Hermes Agent' }).click()
    await row('Hermes Agent').getByText('config.yaml').waitFor()
    await page.evaluate(() => {
      window.failInstall = null
      window.__ai.useAgentsStatus.setState({ state: 'error', message: 'Agents can’t reach Writan any more: closed' })
    })
    await row('Hermes Agent').getByText('can’t reach Writan any more').waitFor()
    check('a bridge error shows over a Connect error from before it', (await row('Hermes Agent').getByText('config.yaml').count()) === 0)

    await status({})
    await next(page)
    await page.getByRole('button', { name: 'Start writing' }).click()
    await dialog(page).waitFor({ state: 'detached' })
    await page.keyboard.press('Control+,')
    await page.locator('.settings-nav-item', { hasText: 'AI agents' }).click()
    const setting = (name) => page.locator('.settings .plugin-row').filter({ has: page.locator('.settings-label', { hasText: new RegExp(`^${name}$`) }) })
    const codex = setting('Codex')
    await codex.getByText('Connected').waitFor()
    await page.evaluate(() => (window.holdInstalled = true))
    await codex.getByRole('button', { name: 'Remove Writan from Codex' }).click()
    await page.getByRole('button', { name: 'Remove', exact: true }).click()
    await page.waitForFunction(() => !window.agentFiles.codex)
    await page.waitForTimeout(300)
    check(
      'after Remove, an agent shows it is busy until a check asked after it is back, never Connected',
      (await codex.getByText('Connected').count()) === 0 && (await codex.getByRole('button', { name: 'Connect Codex' }).count()) === 0,
    )
    await page.evaluate(() => (window.holdInstalled = false))
    await codex.getByRole('button', { name: 'Connect Codex' }).waitFor()
    check('once that check is back, it offers Connect', (await codex.getByText('Connected').count()) === 0)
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
