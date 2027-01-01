// Who can ever see the editor, in a real browser. The plain HTTP half is in ../rules.
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import http from 'node:http'
import { extname, join } from 'node:path'
import { Editor, expect, test } from '../helpers.ts'
import { ageSessions } from '../rules/client.ts'

const heading = (page: import('@playwright/test').Page) => page.getByRole('heading', { level: 1 })
const built = join(import.meta.dirname, '../../examples/workshop/apps/web/dist-live-edit')
const types: Record<string, string> = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css' }

async function site(answer: (url: string) => { type: string; body: string | Buffer } | undefined) {
  const s = http.createServer((req, res) => {
    const a = answer(req.url!)
    res.writeHead(a ? 200 : 404, { 'content-type': a?.type ?? 'text/plain' }).end(a?.body ?? 'not found')
  })
  await new Promise<void>((ok) => s.listen(0, '127.0.0.1', ok))
  return { at: `http://127.0.0.1:${(s.address() as { port: number }).port}`, close: () => (s.closeAllConnections(), s.close()) }
}

test('someone taken off the list loses the toolbar on the page they have open', async ({ editor: e, page, w, person }) => {
  await e.on()
  await e.change(heading(page), 'Only for me')
  await expect(heading(page)).toHaveText('Only for me')
  w.cli('remove', '--data', w.data, person)
  await expect(page.locator('live-edit')).toHaveCount(0, { timeout: 4000 })
  await expect(heading(page)).toHaveText('Todays jobs')
  await page.reload()
  await expect(heading(page)).toHaveText('Todays jobs')
  await expect(page.locator('live-edit')).toHaveCount(0)
})

test('going back after signing out doesn’t bring the editor back', async ({ editor: e, page, w }) => {
  await e.on()
  await e.change(heading(page), 'Only for me')
  await page.goto(`${w.gate}/`)
  await page.getByRole('button', { name: 'Sign out' }).click()
  await expect(page.getByRole('heading', { name: 'Nothing here' })).toBeVisible()
  await page.goBack()
  await page.goBack().catch(() => {})
  // The page just left may be reloading itself without the editor, which cuts this off.
  await expect(() => page.goto(w.app)).toPass()
  await expect(heading(page)).toHaveText('Todays jobs')
  await expect(page.locator('live-edit')).toHaveCount(0)
  // The one place a browser may still hold a copy is the page just left.
  await page.goto(`${w.gate}/`)
  await page.goBack()
  await expect(page.locator('live-edit')).toHaveCount(0)
  e.attacked = true
})

test('a hostile script on the normal page can’t switch it on', async ({ page, w }) => {
  await page.goto(w.app)
  await expect(heading(page)).toHaveText('Todays jobs')
  const got = await page.evaluate(async () => {
    for (const k of ['live', 'live-edit', 'editor', 'proteus', 'PROTEUS_EDITOR_BUILD', 'mode']) {
      localStorage.setItem(k, 'true')
      sessionStorage.setItem(k, 'live-edit')
      document.cookie = `${k}=true; path=/`
    }
    const out: string[] = []
    for (const [path, init] of [['start.js', {}], ['overlay.js', {}], ['api/state', { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' }], ['enter?pass=x', { method: 'POST' }]] as const) out.push(await fetch(`/__live/${path}`, init).then((r) => String(r.status), () => 'blocked'))
    for (const src of ['/__live/start.js', '/__live/overlay.js']) await new Promise((ok) => document.head.append(Object.assign(document.createElement('script'), { type: 'module', src, onload: ok, onerror: ok })))
    return { out, runtime: '__LE__' in globalThis, worker: await navigator.serviceWorker?.register('/__live/overlay.js').then(() => 'registered', () => 'refused') }
  })
  expect(got.out).toEqual(['404', '404', '404', '404'])
  expect(got.runtime).toBe(false)
  expect(got.worker ?? 'refused').toBe('refused')
  await page.reload()
  await expect(heading(page)).toHaveText('Todays jobs')
  await expect(page.locator('live-edit')).toHaveCount(0)
})

test('an editor can’t sign a visitor in from a page of their own', async ({ editor: e, page, w, browser }) => {
  // The editor takes the fresh pass from their own page instead of using it.
  await page.goto(`${w.gate}/`)
  const pass = await page.locator('input[name=pass]').inputValue()
  expect(pass).toHaveLength(43)
  const evil = await site(() => ({ type: 'text/html', body: `<form method="post" action="${w.app}/__live/enter"><input type="hidden" name="pass" value="${pass}"><button>Win a bike</button></form>` }))
  const other = await browser.newContext()
  const p = await other.newPage()
  await p.goto(evil.at)
  await p.getByRole('button').click()
  await p.waitForURL(`${w.app}/**`)
  await p.goto(w.app)
  await expect(heading(p)).toHaveText('Todays jobs')
  await expect(p.locator('live-edit')).toHaveCount(0)
  expect((await other.cookies()).filter((c) => c.name.startsWith('live'))).toEqual([])
  await other.close()
  evil.close()
  e.attacked = true
})

test('the editor build on an ordinary web server shows nothing, even with its page renamed back', async ({ page }) => {
  let renamed = false
  const s = await site((url) => {
    const name = url === '/' ? 'index.html' : url.split('?')[0]!
    const file = join(built, renamed && name === 'index.html' ? 'index.html.editor' : name)
    return existsSync(file) && !readdirSync(built).includes(name.slice(1)) ? { type: types[extname(name)] ?? 'text/plain', body: readFileSync(file) } : undefined
  })
  expect((await page.goto(s.at))!.status()).toBe(404)
  renamed = true
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.goto(s.at)
  await expect.poll(() => errors.join()).toContain('only runs behind its gate')
  await expect(page.locator('live-edit')).toHaveCount(0)
  await expect(page.locator('#root')).toBeEmpty()
  s.close()
})

test('a visitor who is sent an editor’s page by a bad cache gets no toolbar, and the normal page after', async ({ editor: e, page, w, browser }) => {
  await e.on()
  await e.change(heading(page), 'Not for you')
  const seen = new Map<string, { status: number; headers: Record<string, string>; body: Buffer }>()
  page.on('response', async (r) => {
    if (r.request().method() === 'GET' && r.url().startsWith(w.app)) seen.set(r.url(), { status: r.status(), headers: r.headers(), body: await r.body().catch(() => Buffer.alloc(0)) })
  })
  await page.reload()
  await expect(heading(page)).toHaveText('Not for you')
  await expect.poll(() => [...seen.keys()].some((k) => k.includes('overlay.js'))).toBe(true)
  await page.waitForTimeout(300)

  const other = await browser.newContext()
  const p = await other.newPage()
  let first = true
  const served: string[] = []
  await p.route(`${w.app}/**`, async (r) => {
    const hit = seen.get(r.request().url())
    // The page itself comes from the cache once, its files every time.
    if (!hit || (r.request().isNavigationRequest() && !first)) return r.continue()
    if (r.request().isNavigationRequest()) first = false
    served.push(r.request().isNavigationRequest() ? hit.body.toString() : r.request().url())
    await r.fulfill({ status: hit.status, headers: hit.headers, body: hit.body })
  })
  await p.goto(w.app)
  await expect(heading(p)).toHaveText('Todays jobs')
  await expect(p.locator('live-edit')).toHaveCount(0)
  // The editor's own page did reach them, and so did the toolbar's code.
  expect(served[0]).toContain('/__live/start')
  await expect.poll(() => served.some((u) => u.includes('overlay.js'))).toBe(true)
  await other.close()
})

test('the editor build can’t leave a worker behind', async ({ editor: e, page, w }) => {
  const js = readdirSync(join(built, 'assets')).find((f) => f.endsWith('.js'))!
  const got = await page.evaluate((u) => navigator.serviceWorker?.register(u).then(() => 'registered', () => 'refused') ?? 'refused', `${w.app}/assets/${js}`)
  expect(got).toBe('refused')
  e.attacked = true
})

test('going back after being taken off the list doesn’t bring the editor back', async ({ editor: e, page, w, person }) => {
  e.attacked = true
  await e.on()
  await e.change(heading(page), 'Only for me')
  await page.goto('about:blank')
  w.cli('remove', '--data', w.data, person)
  await page.goBack()
  await expect(page.locator('live-edit')).toHaveCount(0, { timeout: 4000 })
  await expect(heading(page)).toHaveText('Todays jobs')
})

test('the cookie is swapped while a page is open, and a copy of the old one ends it', async ({ editor: e, page, w, person, context, playwright }) => {
  const live = async () => (await context.cookies(w.app)).find((c) => c.name === 'live')!.value
  const copied = await live()
  ageSessions(w.data, person, (s) => (s.turned -= 6 * 60))
  await e.on()
  await e.change(heading(page), 'Only for me')
  await expect.poll(live).not.toBe(copied)
  await expect(e.ui.getByRole('button', { name: /^Changes/ })).toBeVisible()
  ageSessions(w.data, person, (s) => (s.turned -= 61))
  const thief = await playwright.request.newContext({ extraHTTPHeaders: { cookie: `live=${copied}` } })
  expect(await (await thief.get(w.app)).text()).not.toContain('__live')
  await expect(page.locator('live-edit')).toHaveCount(0, { timeout: 4000 })
  await thief.dispose()
})

test('near the end it says so, and one press keeps going with the page left as it is', async ({ editor: e, page, w, person }) => {
  await e.on()
  await e.change(heading(page), 'Still here')
  ageSessions(w.data, person, (s) => s.door === 'app' && (s.ends = Math.floor(Date.now() / 1000) + 300))
  await page.evaluate(() => dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })))
  await expect(e.toast).toContainText('You’ll be signed out soon')
  await e.shot('ending')
  // Wherever they are.
  await e.tap(heading(page))
  await expect(e.pop).toContainText('You’ll be signed out soon')
  await e.pop.getByRole('button', { name: 'Close' }).click()
  await e.open()
  await expect(e.sheet).toContainText('You’ll be signed out soon')
  await e.shut()
  const [tab] = await Promise.all([page.context().waitForEvent('page'), e.toast.getByRole('link', { name: 'Stay signed in' }).click()])
  await tab.getByRole('button', { name: 'Edit the site' }).click()
  await expect(tab.locator('live-edit').getByRole('button', { name: 'Edit page' })).toBeVisible()
  await tab.close()
  await page.evaluate(() => dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })))
  await expect(e.toast).not.toContainText('signed out soon')
  await expect(heading(page)).toHaveText('Still here')
})

test('a sign-in that runs out takes every way to edit away, and says what happened', async ({ editor: e, page, w, person }) => {
  await e.on()
  await e.change(heading(page), 'Still here')
  await e.tap(page.getByText('Tell people when'))
  await e.words.fill('Half a sentence')
  await page.evaluate(() => Object.assign(window, { same: true }))
  ageSessions(w.data, person, (s) => s.door === 'app' && (s.ends = Math.floor(Date.now() / 1000) + 4))
  await page.evaluate(() => dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })))
  const card = e.ui.getByRole('alertdialog')
  await expect(card).toContainText('You’ve been signed out', { timeout: 10_000 })
  await expect(card).toContainText('Your change is saved.')
  await expect(card).toContainText('Half a sentence')
  await expect(card.getByRole('link', { name: 'Sign in again' })).toHaveAttribute('href', new RegExp(`^${w.gate}`))
  await e.shot('signed-out')
  for (const gone of [e.pop, e.toast, e.ui.locator('.bar'), e.ui.locator('textarea')]) await expect(gone).toHaveCount(0)
  await heading(page).click()
  await expect(e.pop).toHaveCount(0)
  // The same page all along: nothing was swapped under them without a word.
  expect(await page.evaluate(() => (window as unknown as { same?: boolean }).same)).toBe(true)
  await card.getByRole('button', { name: 'Show the normal site' }).click()
  await expect(heading(page)).toHaveText('Todays jobs')
  await expect(page.locator('live-edit')).toHaveCount(0)
})

test('a site’s own worker can’t keep the editor for the next person', async ({ page, w, person, context }, info) => {
  // As a visitor first: the worker of the normal site keeps every page it sees.
  await page.goto(w.app)
  const has = await page.evaluate(async () => {
    if (!navigator.serviceWorker) return false
    await navigator.serviceWorker.register('/worker.js')
    await navigator.serviceWorker.ready
    return true
  })
  test.skip(!has, 'no workers in this browser')
  await page.reload()
  await expect(heading(page)).toHaveText('Todays jobs')

  await page.goto(w.invite(person, 'Ana Ruiz'))
  await page.getByRole('button', { name: 'Sign in' }).click()
  await page.getByRole('button', { name: 'Edit the site' }).click()
  await page.waitForURL(`${w.app}/`)
  const e = new Editor(page, w, info.project.name)
  await expect(e.ui.getByRole('button', { name: 'Edit page' }), 'the toolbar shows even with the site’s worker in between').toBeVisible()
  const workers = () => page.evaluate(async () => (await navigator.serviceWorker.getRegistrations()).length)
  await expect.poll(() => workers().catch(() => -1)).toBe(0)
  await expect(e.ui.getByRole('button', { name: 'Edit page' })).toBeVisible()
  await e.on()
  await e.change(heading(page), 'Only for me')
  const kept = () =>
    page.evaluate(async () => {
      const out: string[] = []
      for (const k of await caches.keys()) {
        const c = await caches.open(k)
        for (const q of await c.keys()) if (/__LE|__live|Only for me/.test(await (await c.match(q))!.text())) out.push(q.url)
      }
      return out
    })
  await expect.poll(() => kept().catch(() => ['busy'])).toEqual([])

  w.cli('remove', '--data', w.data, person)
  await expect(page.locator('live-edit')).toHaveCount(0, { timeout: 4000 })
  await context.setOffline(true)
  const p = await context.newPage()
  await p.goto(w.app).catch(() => {})
  await expect(p.locator('live-edit')).toHaveCount(0)
  await expect(p.getByText('Only for me')).toHaveCount(0)
  await context.setOffline(false)
})

test('the gate’s pages can’t be framed, opened under a finger, or steered', async ({ editor: e, page, w }) => {
  e.attacked = true
  await e.on()
  await e.change(heading(page), 'Mine')
  const before = w.pulls.length
  const lure = `<button id="go" onclick="w = window.open('${w.gate}/send')">Win a bike</button>`
  const evil = await site(() => ({ type: 'text/html', body: `${lure}<iframe src="${w.gate}/send"></iframe>` }))
  const p = await page.context().newPage()
  await p.goto(evil.at)
  // A frame that was let in would hold our heading. Being unreadable from outside proves nothing.
  // Firefox puts a page of its own there, which never answers.
  await p.waitForTimeout(500)
  for (const f of p.frames().slice(1)) expect(await Promise.race([f.locator('h1').count().catch(() => 0), p.waitForTimeout(2000).then(() => 0)])).toBe(0)

  const [tab] = await Promise.all([page.context().waitForEvent('page'), p.locator('#go').click()])
  // The second press of a double press, landing on Send the moment it is drawn.
  await tab.waitForFunction(() => document.querySelector('form button'))
  const box = await tab.evaluate(() => {
    const r = document.querySelector('form button')!.getBoundingClientRect()
    return [r.x + r.width / 2, r.y + r.height / 2] as const
  })
  await tab.mouse.click(...box)
  await tab.waitForTimeout(200)
  expect(w.pulls.length).toBe(before)
  // The page that opened it has no hold on it.
  expect(await p.evaluate(() => (window as unknown as { w: Window | null }).w?.closed ?? true)).toBe(true)
  // And it works for someone who has seen it.
  await expect(tab.getByRole('button', { name: 'Send' })).toBeVisible()
  await tab.getByRole('button', { name: 'Send' }).click()
  await expect(tab.getByRole('heading', { name: 'Sent' })).toBeVisible()
  evil.close()
})
