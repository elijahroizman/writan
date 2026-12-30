// Someone else's caret stays with what they type: in nearly every frame it's right behind their last
// letter, for the person sharing and for a guest, on a connection that takes 40 ms each way.
//
// Needs the relay: cd src-tauri && cargo build -p collab-relay
import { launch, start, startRelay, check, done, giveName, settled } from './harness.mjs'

const relay = await startRelay()
const [a, b] = await Promise.all([launch({ tauri: false }), launch({ tauri: false })])

/** What's shown on each frame while `from` types: how much text there is, and where their caret is. */
async function watch(from, to) {
  await to.evaluate(() => {
    const seen = (window.__seen = [])
    let on = true
    window.__stop = () => ((on = false), seen)
    const look = () => {
      const caret = document.querySelector('.peer-caret')?.getBoundingClientRect().left ?? null
      seen.push([(document.querySelector('.docx-pages')?.innerText ?? '').replaceAll(/[^m]/g, '').length, caret])
      if (on) requestAnimationFrame(look)
    }
    look()
  })
  for (let i = 0; i < 25; i++) {
    await from.keyboard.press('m')
    await from.waitForTimeout(50)
  }
  await to.waitForTimeout(500)
  const seen = await to.evaluate(() => window.__stop())
  const [first, last] = [seen.find(([, at]) => at !== null), seen.at(-1)]
  const letter = (last[1] - first[1]) / (last[0] - first[0])
  const typing = seen.filter(([n]) => n > first[0] && n < last[0])
  const right = typing.filter(([n, at]) => at !== null && Math.abs(last[0] - n - (last[1] - at) / letter) < 0.3)
  return { share: right.length / typing.length, frames: typing.length }
}

try {
  for (const { page } of [a, b]) {
    await relay.share(page)
    await page.addInitScript(() => {
      window.WebSocket = class extends window.WebSocket {
        send(data) {
          setTimeout(() => super.send(data), 40)
        }
        set onmessage(f) {
          super.onmessage = (e) => setTimeout(() => f(e), 40)
        }
      }
    })
    await start(page)
  }
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.getByRole('button', { name: 'Share on your network' }).click()
  await a.page.getByRole('dialog', { name: 'Share on your network' }).getByRole('button', { name: /Share$/ }).click()
  await giveName(a.page, 'Mia')
  const invite = await settled(() => a.page.evaluate(() => Object.values(window.__collab.useCollab.getState())[0]?.invite), Boolean)
  await a.page.keyboard.press('Escape')
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await giveName(b.page, 'Tom')
  await b.page.waitForFunction(() => window.__docxEditor)
  for (const [who, from, to] of [['the person sharing', a.page, b.page], ['a guest', b.page, a.page]]) {
    await from.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
    await from.keyboard.press('Control+End')
    await from.keyboard.press('Enter')
    await from.keyboard.press('m')
    await to.waitForTimeout(400)
    const { share, frames } = await watch(from, to)
    check(`the caret of ${who} stays with their typing`, frames > 20 && share > 0.8, `${Math.round(share * 100)}% of ${frames} frames`)
  }
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
a.logs.push(...b.logs)
await b.browser.close()
await done(a.browser, a.logs)
