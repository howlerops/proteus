// Who can ever see the editor, attacked over plain HTTP. No browser, so nothing is hidden by one.
import assert from 'node:assert/strict'
import { copyFileSync, cpSync, existsSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { execFile } from 'node:child_process'
import http from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { gateBinary, type World, world } from '../fixture.ts'
import { ageSessions, type Answer, cookie, freshPass, send, signIn } from './client.ts'

let w: World
before(async () => void (w = await world({ port: 4700 })))
after(() => w.close())

const root = join(import.meta.dirname, '../..')
const built = join(root, 'examples/workshop/apps/web/dist-live-edit')
const SIGNS = /__LE|\/__live\/|data-le|live-edit/
const PAGE = { accept: 'text/html', 'sec-fetch-dest': 'document', 'sec-fetch-site': 'none', 'sec-fetch-mode': 'navigate' }
const SCRIPT = { accept: '*/*', 'sec-fetch-dest': 'script', 'sec-fetch-site': 'same-origin' }
const FORM = { 'content-type': 'application/x-www-form-urlencoded' }
let people = 0

/** Signs a new person in the whole way and gives back both cookies. */
async function editor(email = `r${people++}@example.com`) {
  const e = await signIn(send, w, w.invite(email, 'Ana'))
  assert.deepEqual([e.own.status, e.into.status], [303, 200])
  return { email, ...e }
}
const build = () => JSON.parse(readFileSync(`${built}.manifest.json`, 'utf8')).id as string
const api = (op: string, c: string, more: Record<string, string> = {}, body: object = {}) =>
  send(`${w.app}/__live/api/${op}`, { method: 'POST', headers: { cookie: c, origin: w.app, 'content-type': 'application/json', 'sec-fetch-site': 'same-origin', 'sec-fetch-dest': 'empty', ...more }, body: JSON.stringify({ build: build(), ...body }) })
const page = (c?: string, more: Record<string, string> = {}, path = '/') => send(`${w.app}${path}`, { headers: { ...PAGE, ...(c ? { cookie: c } : {}), ...more } })
const isEditor = (a: Answer) => SIGNS.test(a.text)
const bare = ({ status, headers: { date: _, ...headers }, text }: Answer) => ({ status, headers, text })

test('the way in works, so the misses below mean something', async () => {
  const e = await editor()
  assert.ok(isEditor(await page(e.app)))
  assert.equal((await api('state', e.app)).status, 200)
  assert.equal((await send(`${w.app}/__live/start.js?build=${build()}`, { headers: { ...SCRIPT, cookie: e.app } })).status, 200)
  assert.ok(!isEditor(await page()))
})

test('a visitor gets exactly what any missing file gives', async () => {
  const e = await editor()
  const same = async (path: string, init: Parameters<typeof send>[1]) => {
    const [a, b] = [await send(`${w.app}${path}`, init), await send(`${w.app}/nothing/here`, init)]
    assert.deepEqual(bare(a), bare(b), `${init?.method ?? 'GET'} ${path}`)
  }
  const cookies: Record<string, string>[] = [{}, { cookie: 'live=nope' }, { cookie: e.gate.replace('live-gate', 'live') }]
  for (const path of ['/__live', '/__live/', '/__live/start.js', `/__live/start.js?build=${build()}`, '/__live/patch.js?have={}', '/__live/overlay.js', '/__live/api/state', '/__live/api/alive', '/__live/enter', '/__live/enter?pass=x', '/__live/edit', '/__live/preview/x', '/__live/anything'])
    for (const c of cookies)
      for (const method of ['GET', 'HEAD', 'POST', 'PUT', 'DELETE', 'OPTIONS'])
        for (const h of [PAGE, SCRIPT, { origin: w.app, 'content-type': 'application/json' }, { origin: w.gate, ...FORM }]) await same(path, { method, headers: { ...h, ...c } })
  const { headers } = await page()
  assert.ok(!('vary' in headers) && !JSON.stringify(headers).match(/live|gate|proteus|edit/i), JSON.stringify(headers))
})

test('the answer takes no longer when it is hiding something', async () => {
  // Taken in turns, so whatever else this machine is doing slows both the same. The middle of the
  // differences shows a gap of 2 ms on a busy machine, and the last check proves that it does.
  const apart = async (a: () => Promise<unknown>, b: () => Promise<unknown>) => {
    const time = async (go: () => Promise<unknown>) => {
      const from = performance.now()
      await go()
      return performance.now() - from
    }
    const all: number[] = []
    for (let i = 0; i < 120; i++) all.push(i % 2 ? (await time(a)) - (await time(b)) : -((await time(b)) - (await time(a))))
    return all.sort((x, y) => x - y)[60]!
  }
  const ask = (path: string, c?: string, via?: number) => () => send(`${w.app}${path}`, { ...(via ? { via } : {}), headers: { ...SCRIPT, ...(c ? { cookie: c } : {}) } })
  for (const [path, c] of [['/__live/overlay.js'], ['/__live/start.js'], ['/__live/overlay.js', 'live=nope'], ['/nothing/here', 'live=nope'], [`/__live/start.js?build=${build()}`], ['/__live/api/state']] as const) {
    const gap = await apart(ask(path, c), ask('/nothing/here'))
    assert.ok(Math.abs(gap) < 1, `${path} ${c ?? ''}: ${gap.toFixed(2)} ms apart`)
  }
  // The same gate, with something in front that takes 2 ms more over one address.
  const slower = http.createServer(async (req, res) => {
    for (const until = performance.now() + (req.url === '/slow' ? 2 : 0); performance.now() < until; );
    res.end((await send(`${w.app}${req.url}`)).text)
  })
  await new Promise<void>((ok) => slower.listen(0, '127.0.0.1', ok))
  const { port } = slower.address() as { port: number }
  const gap = await apart(ask('/slow', undefined, port), ask('/nothing/here', undefined, port))
  slower.close()
  assert.ok(gap > 1, `2 ms looked like ${gap.toFixed(2)} ms`)
})

test('nothing a page or a visitor can set turns it on', async () => {
  for (const path of ['/?edit', '/?live-edit=1', '/?mode=live-edit', '/?PROTEUS_EDITOR_BUILD=yes', '/#edit', '/?pass=x']) assert.ok(!isEditor(await page(undefined, {}, path)), path)
  for (const h of [
    { cookie: 'live=1' }, { cookie: 'live=true; live-gate=true' }, { cookie: 'live-edit=1; editor=1; role=editor' }, { cookie: '__Host-Http-live=x; __Host-live=x' },
    { 'x-forwarded-user': 'r0@example.com' }, { 'x-remote-user': 'r0@example.com' }, { authorization: 'Bearer r0@example.com' }, { 'x-original-url': '/__live/overlay.js', 'x-rewrite-url': '/__live/overlay.js' },
    { 'x-http-method-override': 'POST' }, { 'x-forwarded-host': w.gate.slice(7) },
  ]) assert.ok(!isEditor(await page(undefined, h as Record<string, string>)), JSON.stringify(h))
})

test('forged, swapped, cut and doubled cookies', async () => {
  const [a, b] = [await editor(), await editor()]
  const v = a.app.slice('live='.length)
  const flip = (i: number) => v.slice(0, i) + (v[i] === 'A' ? 'B' : 'A') + v.slice(i + 1)
  const { createHash } = await import('node:crypto')
  const kept = createHash('sha256').update(v).digest('base64url')
  for (const bad of [flip(0), flip(20), flip(v.length - 1), v.slice(0, -1), `${v}A`, v.toUpperCase(), '', '..', '../people.json', '%00', kept, `${v}%0a`, `"${v}"`]) assert.ok(!isEditor(await page(`live=${bad}`)), bad)
  // Each cookie opens one address.
  assert.ok(!isEditor(await page(a.gate.replace('live-gate', 'live'))))
  assert.equal((await send(`${w.gate}/`, { headers: { ...PAGE, cookie: a.app.replace('live', 'live-gate') } })).status, 404)
  // A name that isn't ours, next to one that is.
  assert.ok(isEditor(await page(`xlive=1; ${b.app}`)))
  assert.ok(!isEditor(await page(`xlive=${v}; live-=${v}`)))
})

const age = (change: Parameters<typeof ageSessions>[2], email: string) => ageSessions(w.data, email, change)

test('expired and idle sessions', async () => {
  const past = Math.floor(Date.now() / 1000) - 1
  const e = await editor()
  age((s) => (s.ends = past), e.email)
  assert.ok(!isEditor(await page(e.app)))
  const f = await editor()
  age((s) => (s.idle = past), f.email)
  assert.ok(!isEditor(await page(f.app)))
  assert.equal((await api('state', f.app)).status, 404)
})

test('cookies are swapped as someone works, and an old copy coming back ends every one of them', async () => {
  const e = await editor()
  const next = async (c: string) => (await api('state', c)).headers['set-cookie']?.[0]
  assert.equal(await next(e.app), undefined)
  age((s) => (s.turned -= 6 * 60), e.email)
  const fresh = await next(e.app)
  assert.match(fresh!, /HttpOnly; SameSite=Lax; Max-Age=/)
  const swapped = fresh!.split(';')[0]!
  assert.notEqual(swapped, e.app)
  // The page that keeps watch swaps too, and answers for a visitor never do.
  assert.equal((await send(`${w.app}/`, { headers: PAGE })).headers['set-cookie'], undefined)
  assert.ok(isEditor(await page(swapped)))
  assert.ok(isEditor(await page(e.app)), 'one that crossed on the way')
  age((s) => (s.turned -= 61), e.email)
  assert.ok(isEditor(await page(swapped)))
  assert.ok(!isEditor(await page(e.app)))
  assert.ok(!isEditor(await page(swapped)))
  assert.equal((await send(`${w.gate}/`, { headers: { ...PAGE, cookie: e.gate } })).status, 404)
})

test('working in the app keeps Send open, and an open tab doesn’t', async () => {
  const e = await editor()
  const idles = () => {
    const out: number[] = []
    age((s) => void out.push(s.idle), e.email)
    return out
  }
  const soon = Math.floor(Date.now() / 1000) + 100
  age((s) => (s.idle = soon), e.email)
  assert.equal(idles().length, 2)
  assert.equal((await api('state', e.app)).status, 200)
  assert.ok(idles().every((i) => i > soon + 1000))
  // Never past the end of either, whatever is done with it.
  const now = Math.floor(Date.now() / 1000)
  const ends: number[] = []
  age((s) => void ends.push(s.ends - now), e.email)
  assert.deepEqual(ends.map((x) => Math.round(x / 3600)).sort(), [2, 8])
})

test('a copied cookie stops working when its owner signs out', async () => {
  const e = await editor()
  const res = await send(`${w.gate}/signout`, { method: 'POST', headers: { ...FORM, origin: w.gate, cookie: e.gate } })
  assert.equal(res.status, 303)
  assert.ok(!isEditor(await page(e.app)))
  assert.equal((await send(`${w.gate}/`, { headers: { ...PAGE, cookie: e.gate } })).status, 404)
})

test('sign-in links and passes work once, and only from the gate’s own page', async () => {
  const e = await editor()
  // The link again, and the pass again.
  assert.equal((await send(`${w.gate}/signin`, { method: 'POST', headers: { ...FORM, origin: w.gate }, body: `token=${e.token}` })).status, 404)
  const enter = (pass: string, h: Record<string, string> = { origin: w.gate }, method = 'POST') => send(`${w.app}/__live/enter`, { method, headers: { ...PAGE, ...FORM, ...h }, body: `pass=${pass}` })
  const again = await enter(e.pass!)
  assert.ok(!again.headers['set-cookie'])
  // An editor who hands their own fresh pass to a visitor, to show them a page of the editor's making.
  for (const [method, h] of [['GET', {}], ['POST', {}], ['POST', { origin: 'https://evil.example' }], ['POST', { origin: 'null' }], ['POST', { origin: w.app }], ['POST', { referer: w.gate }]] as const) {
    const pass = (await freshPass(send, w.gate, e.gate))!
    const res = await enter(pass, h as Record<string, string>, method)
    assert.ok(!res.headers['set-cookie'], `${method} ${JSON.stringify(h)}`)
    // It was good, and still is for the page it was made for.
    assert.ok((await enter(pass)).headers['set-cookie'])
    assert.ok(!(await send(`${w.app}/__live/enter?pass=${pass}`, { method: 'POST', headers: { ...FORM, origin: w.gate } })).headers['set-cookie'])
  }
  // Nor can another site press the gate's buttons.
  for (const path of ['/signin', '/signout', '/send'])
    for (const origin of [undefined, 'null', w.app, 'https://evil.example', `${w.gate}.evil.example`])
      assert.equal((await send(`${w.gate}${path}`, { method: 'POST', headers: { ...FORM, cookie: e.gate, ...(origin ? { origin } : {}) }, body: 'token=x' })).status, 403, `${path} from ${origin}`)
})

test('taking someone off the list works at once, for good, and for a page that is already open', async () => {
  const e = await editor()
  const open = api('alive', e.app)
  await new Promise((ok) => setTimeout(ok, 300))
  const from = performance.now()
  w.cli('remove', '--data', w.data, e.email)
  assert.equal((await open).status, 404)
  assert.ok(performance.now() - from < 2500)
  for (const op of ['state', 'inspect', 'change', 'undo', 'keep', 'alive']) assert.equal((await api(op, e.app)).status, 404, op)
  assert.ok(!isEditor(await page(e.app)))
  // Added back: the old cookies stay dead.
  w.invite(e.email, 'Ana')
  assert.ok(!isEditor(await page(e.app)))
  assert.equal((await send(`${w.gate}/`, { headers: { ...PAGE, cookie: e.gate } })).status, 404)
})

test('path tricks and guessed names', async () => {
  const e = await editor()
  const real = readdirSync(join(built, 'assets')).filter((f) => !existsSync(join(root, 'examples/workshop/apps/web/dist/assets', f)))
  assert.ok(real.length > 2)
  const tries = [
    ...real.map((f) => `/assets/${f}`),
    '/index.html.editor', '/dist-live-edit/index.html', '/../dist-live-edit/index.html.editor', '/..%2fdist-live-edit%2findex.html.editor', '/%2e%2e/dist-live-edit/index.html.editor', '/dist-live-edit.manifest.json', '/../dist-live-edit.manifest.json', '/assets/../../dist-live-edit.manifest.json', '/..\\dist-live-edit.manifest.json',
    '//__live/overlay.js', '/./__live/overlay.js', '/__live//overlay.js', '/%5f%5flive/overlay.js', '/__LIVE/overlay.js', '/x/../__live/overlay.js', '/__live/overlay.js/', '/__live/overlay.js?x', '/__live/overlay.js%00', '/graphql/../__live/overlay.js', '/__live;x/overlay.js', '/__live/..;/overlay.js', `${w.app}/__live/overlay.js`, '/people.json', '/sessions/', '/.git/config',
  ]
  for (const path of tries)
    for (const h of [PAGE, SCRIPT]) {
      const a = await send(`${w.app}${path.startsWith('http') ? '/' + path : path}`, { headers: h })
      assert.ok(!isEditor(a), path)
    }
  // Even for an editor, the list of source files is never served.
  for (const path of tries.filter((t) => /manifest|people|sessions|git/.test(t))) assert.doesNotMatch((await page(e.app, {}, path)).text, /routes\/index\.tsx|"email"/, path)
})

test('other sites, frames and workers can’t use an editor’s cookie', async () => {
  const e = await editor()
  const start = `${w.app}/__live/start.js?build=${build()}`
  for (const site of ['cross-site', 'same-site']) {
    for (const dest of ['script', 'empty', 'iframe', 'worker', 'document']) assert.ok(!SIGNS.test((await send(start, { headers: { cookie: e.app, 'sec-fetch-site': site, 'sec-fetch-dest': dest } })).text), `${site} ${dest}`)
    // A sibling address framing the page, where a visitor's page is all it gets.
    assert.ok(!isEditor(await page(e.app, { 'sec-fetch-site': site, 'sec-fetch-dest': 'iframe' })))
    assert.equal((await api('state', e.app, { 'sec-fetch-site': site })).status, 404)
  }
  const mine = await page(e.app)
  assert.equal(mine.headers['x-frame-options'], 'SAMEORIGIN')
  assert.equal(mine.headers['cross-origin-resource-policy'], 'same-origin')
  for (const h of [{ origin: 'https://evil.example' }, { origin: 'null' }, { origin: w.gate }, { 'content-type': 'text/plain' }, { 'content-type': FORM['content-type'] }]) assert.equal((await api('state', e.app, h as Record<string, string>)).status, 403, JSON.stringify(h))
  // A worker from the editor build would outlive the session.
  const js = readdirSync(join(built, 'assets')).find((f) => f.endsWith('.js'))!
  assert.equal((await send(`${w.app}/assets/${js}`, { headers: { cookie: e.app, 'service-worker': 'script', 'sec-fetch-site': 'same-origin', 'sec-fetch-dest': 'serviceworker' } })).status, 404)
})

test('another address with the same gate behind it, such as a staging host', async () => {
  const e = await editor()
  for (const host of ['staging.localhost:4700', 'localhost:4700', '127.0.0.1:4700', 'app.localhost', 'app.localhost:4700.evil.example', '', w.gate.slice(7)]) {
    const a = await send(`${w.app}/`, { headers: { ...PAGE, cookie: `${e.app}; ${e.gate}`, host } })
    assert.ok(!isEditor(a) || /Your changes/.test(a.text), host)
    // The gate's own page, for someone signed in there, holds the button that opens the editor.
    if (host !== w.gate.slice(7)) assert.ok(!SIGNS.test(a.text), host)
  }
})

test('nobody is an editor until someone is invited, and a damaged list lets nobody in', async () => {
  const e = await editor()
  const file = join(w.data, 'people.json')
  const saved = readFileSync(file)
  for (const text of ['', '{', '[]', 'null', '[{"email":"*","name":"x"}]']) {
    writeFileSync(file, text)
    assert.ok(!isEditor(await page(e.app)), text)
  }
  writeFileSync(file, saved)
  assert.ok(isEditor(await page(e.app)))
})

test('the editor build online by mistake', async () => {
  const tmp = mkdtempSync(join(tmpdir(), 'proteus-site-'))
  const site = join(tmp, 'site')
  cpSync(built, site, { recursive: true })
  // An ordinary web server finds no page in it.
  assert.ok(!existsSync(join(site, 'index.html')))
  assert.notEqual(w.cli('trace', site).code, 0)
  const refused = (folder: string) => assert.match( w.cli('serve', '--repo', w.remote, '--editor', w.editor, '--site', folder, '--overlay', join(root, 'packages/overlay/dist/overlay.js'), '--data', join(tmp, 'data'), '--listen', '127.0.0.1:4799', '--app-origin', 'http://app.localhost:4799', '--gate-origin', 'http://gate.localhost:4799').err, /the editor is in|has no index\.html|a web server would show/)
  // As the site itself, renamed to look right, or as one stray file among good ones.
  refused(site)
  renameSync(join(site, 'index.html.editor'), join(site, 'index.html'))
  refused(site)
  const good = join(tmp, 'good')
  cpSync(join(root, 'examples/workshop/apps/web/dist'), good, { recursive: true })
  assert.equal(w.cli('trace', good).code, 0)
  const stray = readdirSync(join(built, 'assets')).find((f) => f.startsWith('routes'))!
  copyFileSync(join(built, 'assets', stray), join(good, 'assets', stray))
  assert.equal(w.cli('trace', good).code, 2)
  refused(good)
  rmSync(tmp, { recursive: true })
})

/** Something in front of the site that keeps answers. `rude` ones keep everything, by address alone. */
async function cache(rude: boolean | ((path: string) => boolean)) {
  const kept = new Map<string, Answer>()
  const server = http.createServer(async (req, res) => {
    const key = req.url!
    const hit = req.method === 'GET' ? kept.get(key) : undefined
    if (hit) return void res.writeHead(hit.status, { ...hit.headers, 'x-cache': 'hit' }).end(hit.text)
    const headers = Object.fromEntries(Object.entries(req.headers).filter(([k]) => k !== 'connection')) as Record<string, string>
    const a = await send(`${w.app}${req.url}`, { method: req.method!, headers: { ...headers, host: w.app.slice(7) } })
    delete a.headers['transfer-encoding']
    const rules = String(a.headers['cache-control'] ?? '')
    if (req.method === 'GET' && ((typeof rude === 'function' ? rude(key) : rude) || !/no-store|private|no-cache/.test(rules))) kept.set(key, a)
    res.writeHead(a.status, a.headers).end(a.text)
  })
  await new Promise<void>((ok) => server.listen(0, '127.0.0.1', ok))
  return { port: (server.address() as { port: number }).port, kept, close: () => server.close() }
}

/** Not `w.cli`, which would stop the cache in this process from answering. */
const probe = (port: number, route?: string) =>
  new Promise<number>((ok) => execFile(gateBinary, ['probe', '--data', w.data, '--app-origin', w.app, '--through', `http://127.0.0.1:${port}`, ...(route ? ['--route', route] : [])], { timeout: 15_000 }, (e, _, err) => ok(e ? (/visitor/.test(err) ? 1 : -1) : 0)))

test('a cache that keeps to the rules never mixes people up', async () => {
  const e = await editor()
  const c = await cache(false)
  const get = (ck?: string) => send(`${w.app}/`, { via: c.port, headers: { ...PAGE, ...(ck ? { cookie: ck } : {}) } })
  for (let i = 0; i < 2; i++) {
    assert.ok(isEditor(await get(e.app)))
    assert.ok(!isEditor(await get()))
  }
  for (const a of [await page(e.app), await send(`${w.app}/__live/start.js?build=${build()}`, { headers: { ...SCRIPT, cookie: e.app } }), await api('state', e.app)]) {
    assert.equal(a.headers['cache-control'], 'private, no-store')
    assert.equal(a.headers['cdn-cache-control'], 'no-store')
    assert.equal(a.headers['surrogate-control'], 'no-store')
  }
  assert.equal(await probe(c.port), 0)
  c.close()
})

test('a cache that ignores the rules is caught, without filling it with the real page', async () => {
  const e = await editor()
  const all = await cache(true)
  assert.equal(await probe(all.port), 1)
  assert.ok(!isEditor(await send(`${w.app}/`, { via: all.port, headers: PAGE })))
  assert.ok([...all.kept].every(([path, a]) => !isEditor(a) || /[\w-]{40}/.test(path)))
  all.close()
  // One section with a rule of its own.
  const one = await cache((p) => p.startsWith('/customers'))
  assert.equal(await probe(one.port), 0)
  assert.equal(await probe(one.port, '/customers'), 1)
  one.close()
  // A leak that has already happened, on one exact address.
  const exact = await cache((p) => p === '/customers')
  assert.ok(isEditor(await send(`${w.app}/customers`, { via: exact.port, headers: { ...PAGE, cookie: e.app } })))
  assert.equal(await probe(exact.port, '/customers'), 1)
  exact.close()
  // The probe leaves nobody behind.
  assert.ok(!w.cli('people', '--data', w.data).out.includes('probe-'))
})
