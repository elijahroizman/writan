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

