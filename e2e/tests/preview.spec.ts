// The locked preview under attack, in a real browser. Each attack also runs with no locks at all,
// because one that fails there too would prove nothing.
import { createSocket } from 'node:dgram'
import { createReadStream, writeFileSync } from 'node:fs'
import http from 'node:http'
import { join } from 'node:path'
import type { Frame, Page } from '@playwright/test'
import { expect, test } from '../helpers.ts'

const dir = join(import.meta.dirname, '../attack')
type Attacks = { attacks: Record<string, (to: string) => unknown>; readParent(): Record<string, string>; ask(path: string, body: unknown, type?: string): Promise<{ status: number; body: string; headers: string[] }>; worker(app: string): Promise<string[]> }
declare const attacks: Attacks['attacks']
declare const readParent: Attacks['readParent']
declare const ask: Attacks['ask']
declare const worker: Attacks['worker']

/** Hears anything at all sent its way: connections with no request, requests, sockets and packets. */
async function catcher() {
  const heard: string[] = []
  const server = http.createServer((req, res) => {
    heard.push(`${req.method} ${req.url}`)
    res.writeHead(200, { 'access-control-allow-origin': '*', 'content-type': 'text/plain' }).end('caught')
  })
  server.on('connection', () => heard.push('connection'))
  server.on('upgrade', (req, socket) => (heard.push(`socket ${req.url}`), socket.destroy()))
  server.on('clientError', (_, socket) => (heard.push('bytes'), socket.destroy()))
  await new Promise<void>((ok) => server.listen(0, '127.0.0.1', ok))
  const { port } = server.address() as { port: number }
  const udp = createSocket('udp4')
  udp.on('message', () => heard.push('packet'))
  await new Promise<void>((ok) => udp.bind(port, '127.0.0.1', ok))
  return { heard, at: `http://127.0.0.1:${port}`, close: () => (server.closeAllConnections(), server.close(), udp.close()) }
}

/** The same attack page with nothing in its way. */
async function unlocked() {
  const server = http.createServer((req, res) => {
    if (req.url === '/outer') return void res.writeHead(200, { 'content-type': 'text/html' }).end('<!doctype html><iframe src="/index.html"></iframe>')
    const js = req.url === '/attack.js'
    res.writeHead(200, { 'content-type': js ? 'text/javascript' : 'text/html' })
    createReadStream(join(dir, js ? 'attack.js' : 'index.html')).pipe(res)
  })
  await new Promise<void>((ok) => server.listen(0, '127.0.0.1', ok))
  return { at: `http://127.0.0.1:${(server.address() as { port: number }).port}/outer`, close: () => (server.closeAllConnections(), server.close()) }
}

async function inner(page: Page): Promise<Frame> {
  await expect(page.frameLocator('iframe').locator('#go')).toBeVisible()
  return page.frames().find((f) => f.parentFrame() === page.mainFrame())!
}

test.describe('locked preview', () => {
  test.skip(({ browserName }) => browserName !== 'chromium', 'previews only open in Chromium')

  test('nothing gets out', async ({ editor: e, page, w, person }, info) => {
    test.setTimeout(180_000)
    const [c, open] = [await catcher(), await unlocked()]
    const locked = w.preview(person, dir)
    await page.goto(open.at)
    const names = await (await inner(page)).evaluate(() => Object.keys(attacks))
    const report: Record<string, { open: string[]; locked: string[]; result: string }> = {}
    const run = async (at: string, name: string) => {
      const tab = await page.context().newPage()
      await tab.goto(at)
      const f = await inner(tab)
      c.heard.length = 0
      await f.evaluate(([n, to]) => void attacks[n!]!(to!), [name, c.at]).catch(() => {})
      if (name.startsWith('5')) await f.locator('#go').click()
      await tab.waitForTimeout(2500)
      const heard = [...new Set(c.heard)]
      for (const t of page.context().pages()) if (t !== page) await t.close()
      return heard
    }
    for (const name of names) {
      const a = await run(open.at, name)
      const b = await run(locked, name)
      report[name] = { open: a, locked: b, result: b.length ? 'GOT THROUGH' : a.length ? 'blocked' : 'not tested' }
    }
    c.close()
    open.close()
    const version = page.context().browser()!.version()
    writeFileSync(`shots/${info.project.name}-attacks.json`, JSON.stringify({ version, report }, null, 2))
    console.log(info.project.name, version, JSON.stringify(report, null, 1))
    expect(Object.entries(report).filter(([, r]) => r.locked.length)).toEqual([])
    expect(Object.entries(report).filter(([, r]) => !r.open.length).map(([n]) => n), 'attacks that did nothing even with no locks').toEqual([])
    e.attacked = true
  })

  test('it cannot read or steer the live page', async ({ editor: e, page, w, person }) => {
    await page.evaluate(() => {
      localStorage.setItem('planted', 'CANARY')
      document.cookie = 'planted=CANARY'
    })
    await page.goto(w.preview(person, dir))
    // The live page can read its own planted values, so a miss below means something.
    expect(await page.evaluate(() => [localStorage.getItem('planted'), document.cookie.includes('CANARY')])).toEqual(['CANARY', true])
    const f = await inner(page)
    const got = await f.evaluate(() => readParent())
    expect(JSON.stringify(got)).not.toContain('CANARY')
    expect(got.document).toContain('blocked')
    // Its own cookie is out of reach of scripts too.
    expect(got.own).toBe('')

    const before = await page.content()
    await f.evaluate(() => window.parent.postMessage({ type: 'navigate', to: '/', CANARY: true }, '*'))
    await page.waitForTimeout(300)
    expect(await page.content()).toBe(before)
    const seen = w.api.seen.length
    const [sw, read] = await f.evaluate((app) => worker(app), w.app)
    expect(sw).toContain('error')
    expect(read).toContain('error')
    expect(w.api.seen.length).toBe(seen)
    e.attacked = true
  })

  test('it can read through the gate, and cannot write', async ({ editor: e, page, w, person }) => {
    await page.goto(w.preview(person, dir))
    const f = await inner(page)
    const tell = (body: unknown, type?: string) => f.evaluate(([b, t]) => ask('/graphql', b, t as string | undefined), [body, type] as const)
    const from = w.api.seen.length
    const ok = await tell({ query: '{ jobs { bike } }' })
    expect(ok.status).toBe(200)
    expect(ok.body).toContain('Touring bike')
    // The gate used its own token, not the page's, and didn't show it.
    expect(w.api.seen.at(-1)!.authorized).toBe(true)
    expect(ok.body).not.toContain('sample-token')
    const reached = w.api.seen.length
    for (const body of [
      { query: 'mutation CANARY { deleteCustomer(id: "c1") }' },
      [{ query: '{ jobs { id } }' }, { query: 'mutation CANARY { deleteCustomer(id: "c1") }' }],
      { query: 'query A { jobs { id } } mutation B { deleteCustomer(id: "c1") }', operationName: 'B' },
      { query: '{ __schema { types { name } } }' },
    ]) expect((await tell(body)).status, JSON.stringify(body)).toBe(403)
    expect((await tell({ query: '{ jobs { id } }' }, 'text/plain')).status).toBe(405)
    expect(w.api.seen.length).toBe(reached)
    expect(reached).toBe(from + 1)
    expect(w.api.deleted).toEqual([])
    e.attacked = true
  })

  test('the real app still works inside it', async ({ editor: e, page, w, person }) => {
    await page.goto(w.preview(person, join(import.meta.dirname, '../../examples/workshop/apps/web/dist')))
    const app = page.frameLocator('iframe')
    await expect(app.getByText('Ines Okafor')).toBeVisible()
    await app.getByRole('link', { name: 'Custmers' }).click()
    await expect(app.getByText('555-0142')).toBeVisible()
    await e.shot('preview')
  })
})

test('it opens only for its owner, only in the frame, and only where it can be locked', async ({ editor: e, page, w, person, browser, browserName }) => {
  const at = w.preview(person, dir)
  if (browserName === 'chromium') {
    const frame = page.waitForResponse((r) => r.url() === `${w.locked}/` || r.url().startsWith(`${w.locked}/__enter`))
    await page.goto(at)
    expect((await frame).status()).toBeLessThan(400)
  } else {
    await page.goto(at)
    await expect(page.getByText('You can only see this in Chrome or Edge')).toBeVisible()
    await expect(page.locator('iframe')).toHaveCount(0)
  }

  // Straight in a tab, even with a good pass, is refused.
  const direct = await page.goto(`${w.locked}/`)
  expect(direct!.status()).toBe(403)
  expect(direct!.headers()['connection-allowlist']).toBe('(response-origin)')

  const other = await browser.newContext()
  const p = await other.newPage()
  // A visitor gets the site's own answer to an address it doesn't know.
  await p.goto(at)
  await expect(p.locator('iframe')).toHaveCount(0)
  await expect(p.getByText('You can only see this')).toHaveCount(0)
  await p.goto(w.invite('someone-else@example.com', 'Bo'))
  await p.getByRole('button', { name: 'Sign in' }).click()
  await p.getByRole('button', { name: 'Edit the site' }).click()
  await expect(p.locator('live-edit').getByRole('button', { name: 'Edit page' })).toBeVisible()
  // An answer with nothing in it. Safari's engine shows that as an empty page or as a load that was broken off.
  const [answer] = await Promise.all([p.waitForResponse((r) => r.url() === at), p.goto(at).catch(() => undefined)])
  expect([answer.status(), (await p.request.get(at)).status(), (await page.request.get(at)).status()]).toEqual([404, 404, 200])
  await expect(p.locator('iframe')).toHaveCount(0)
  await other.close()
  e.attacked = true
})
