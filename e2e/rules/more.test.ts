// What a separate reviewer broke, and what no test had noticed missing.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import net from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { gateBinary, type World, world } from '../fixture.ts'
import { type Answer, send, signIn } from './client.ts'

const root = join(import.meta.dirname, '../..')
const web = join(root, 'examples/workshop/apps/web')
const built = join(web, 'dist-live-edit')
const SIGNS = /__LE|\/__live\/|data-le|live-edit/
const FORM = { 'content-type': 'application/x-www-form-urlencoded' }
const PAGE = { accept: 'text/html', 'sec-fetch-dest': 'document', 'sec-fetch-site': 'none' }
const tmp = mkdtempSync(join(tmpdir(), 'proteus-more-'))
const PORT = 4712
const app = 'https://app.example.com'
const gate = 'https://proteus.example.net'
let w: World
let secure: ReturnType<typeof spawn>
let upstream: http.Server
const heard: http.IncomingMessage[] = []
let slow = false

const args = (more: Record<string, string> = {}) => {
  const all: Record<string, string> = {
    repo: w.remote, editor: w.editor, site: join(tmp, 'site'), overlay: join(root, 'packages/overlay/dist/overlay.js'), data: join(tmp, 'data'), listen: `127.0.0.1:${PORT}`,
    'app-origin': app, 'gate-origin': gate, proxy: `/api=http://127.0.0.1:${(upstream.address() as net.AddressInfo).port}`, ...more,
  }
  return ['serve', ...Object.entries(all).filter(([, v]) => v).flatMap(([k, v]) => [`--${k}`, v])]
}
/** As it is behind something that ends https and passes the name on. */
const ask = (url: string, init: Parameters<typeof send>[1] = {}) => {
  const u = /^https:\/\/([^/]+)(.*)$/s.exec(url)!
  return send(`http://${u[1]}${u[2] || '/'}`, { ...init, via: PORT })
}

before(async () => {
  w = await world({ port: 4710 })
  cpSync(join(web, 'dist'), join(tmp, 'site'), { recursive: true })
  mkdirSync(join(tmp, 'site/.well'), { recursive: true })
  writeFileSync(join(tmp, 'site/.env'), 'SECRET=1')
  writeFileSync(join(tmp, 'site/.well/x.txt'), 'SECRET=1')
  upstream = http.createServer((req, res) => {
    heard.push(req)
    if (!slow) res.end('from the API')
  })
  await new Promise<void>((ok) => upstream.listen(0, '127.0.0.1', ok))
  secure = spawn(gateBinary, args(), { stdio: ['ignore', 'ignore', 'pipe'] })
  await new Promise<void>((ok, fail) => {
    secure.stderr!.on('data', (d) => String(d).includes('listening') && ok())
    secure.once('exit', () => fail(new Error('the https gate did not start')))
  })
})
after(() => {
  secure.kill()
  upstream.closeAllConnections()
  upstream.close()
  w.close()
  rmSync(tmp, { recursive: true })
})

const at = { http: () => ({ app: w.app, gate: w.gate, data: w.data, ask: send }), https: () => ({ app, gate, data: join(tmp, 'data'), ask }) }
let people = 0
async function editor(where: keyof typeof at = 'https') {
  const s = at[where]()
  const email = `m${people++}@example.com`
  const link = w.cli('invite', '--data', s.data, '--gate-origin', s.gate, '--name', 'Ana', email).out.trim()
  return { email, ...(await signIn(s.ask, s, link)) }
}

test('over https the cookies are locked down, and a browser that hides where a request comes from gets nothing', async () => {
  const e = await editor()
  for (const [a, name] of [[e.own, '__Host-Http-live-gate='], [e.into, '__Host-Http-live=']] as const) {
    const c = a.headers['set-cookie']![0]!
    assert.ok(c.startsWith(name), c)
    for (const part of ['Path=/', 'HttpOnly', 'Secure', 'SameSite=Lax']) assert.ok(c.split('; ').includes(part), `${name} ${part}`)
    assert.doesNotMatch(c, /domain/i)
    assert.ok(Number(/Max-Age=(\d+)/.exec(c)![1]) <= 8 * 3600)
    assert.match(String(a.headers['cache-control']), /no-store/)
  }
  assert.match((await ask(`${app}/`, { headers: { ...PAGE, cookie: e.app } })).text, SIGNS)
  assert.doesNotMatch((await ask(`${app}/`, { headers: { accept: 'text/html', cookie: e.app } })).text, SIGNS)
  // The plain names mean nothing here.
  assert.doesNotMatch((await ask(`${app}/`, { headers: { ...PAGE, cookie: e.app.replace('__Host-Http-', '') } })).text, SIGNS)
  for (const host of ['APP.example.com', 'app.example.com:443']) assert.match((await ask(`${app}/`, { headers: { ...PAGE, host, cookie: e.app } })).text, SIGNS, host)
})

test('a cookie from one gate opens no other, even with the same key and people', async () => {
  const e = await editor('http')
  const no = w.cli(...args({ data: w.data, listen: '127.0.0.1:4713', 'gate-origin': 'http://gate2.localhost:4713', proxy: '' }))
  assert.match(no.err, /another gate is running on the data folder/)
  const data = join(tmp, 'staging')
  cpSync(w.data, data, { recursive: true })
  const other = spawn(gateBinary, args({ data, listen: '127.0.0.1:4713', 'app-origin': 'http://staging.localhost:4713', 'gate-origin': 'http://gate2.localhost:4713', proxy: '' }), { stdio: ['ignore', 'ignore', 'pipe'] })
  await new Promise<void>((ok) => other.stderr!.on('data', (d) => String(d).includes('listening') && ok()))
  assert.match((await send(`${w.app}/`, { headers: { ...PAGE, cookie: e.app } })).text, SIGNS)
  assert.doesNotMatch((await send('http://staging.localhost:4713/', { headers: { ...PAGE, cookie: e.app } })).text, SIGNS)
  other.kill()
})

test('every page on the gate’s own address runs nothing, can’t be framed and isn’t kept', async () => {
  const e = await editor()
  for (const [method, path, c] of [['GET', '/', ''], ['GET', '/', e.gate], ['GET', '/signin', ''], ['GET', '/signin?token=x', ''], ['GET', '/send', e.gate], ['GET', '/send', ''], ['GET', '/nothing', ''], ['POST', '/send', e.gate], ['POST', '/signout', '']] as const) {
    const a = await ask(`${gate}${path}`, { method, headers: { ...PAGE, ...(c ? { cookie: c } : {}) } })
    const csp = String(a.headers['content-security-policy'])
    for (const rule of ["default-src 'none'", "frame-ancestors 'none'", "base-uri 'none'", `form-action 'self'${path === '/' && c ? ` ${app}` : ''};`]) assert.ok(csp.includes(rule), `${method} ${path} ${rule}`)
    assert.doesNotMatch(csp, /script-src|unsafe/)
    assert.match(String(a.headers['cache-control']), /no-store/)
    assert.equal(a.headers['cross-origin-opener-policy'], 'same-origin')
    assert.equal(a.headers['x-content-type-options'], 'nosniff')
    assert.doesNotMatch(a.text, /<script/i)
  }
})

test('nobody can tell what the gate’s address is for without a good link', async () => {
  const pages = await Promise.all(['/', '/signin', '/signin?token=x', '/signin?x=y', '/send', '/anything'].map((p) => ask(`${gate}${p}`, { headers: PAGE })))
  for (const a of pages) {
    if (a.status === 303) continue
    assert.equal(a.status, 404)
    assert.doesNotMatch(a.text, /edit|site|sign in|proteus|deserialize/i)
  }
  assert.equal(new Set(pages.filter((a) => a.status === 404).map((a) => a.text)).size, 1)
})

const fields = (a: Answer) => Object.fromEntries([...a.text.matchAll(/name="(token|version)" value="([^"]*)"/g)].map((m) => [m[1], m[2]])) as { token: string; version: string }

test('Send needs the form it was shown with, on the session it was shown to', async () => {
  const [a, b] = [await editor('http'), await editor('http')]
  const shown = async (c: string) => fields(await send(`${w.gate}/send?pick=1`, { headers: { ...PAGE, cookie: c } }))
  const m = JSON.parse(readFileSync(`${built}.manifest.json`, 'utf8')) as { id: string; files: string[] }
  for (const e of [a, b]) {
    const api = (op: string, body: object) => send(`${w.app}/__live/api/${op}`, { method: 'POST', headers: { cookie: e.app, origin: w.app, 'content-type': 'application/json' }, body: JSON.stringify({ build: m.id, ...body }) })
    const mark = `${m.files.findIndex((f) => f.endsWith('routes/index.tsx'))}.0`
    const { texts } = JSON.parse((await api('inspect', { marks: [mark], texts: ['Todays jobs'] })).text)
    // Marks from another release are turned away.
    assert.equal((await api('inspect', { build: 'old', marks: [mark], texts: [] })).status, 409)
    assert.equal((await api('change', { edit: { kind: 'words', at: texts[0].at, from: 'Todays jobs', to: "Today's jobs" }, route: '/', version: 0 })).status, 200)
  }
  const press = (c: string, f: Record<string, string>) => send(`${w.gate}/send`, { method: 'POST', headers: { ...FORM, origin: w.gate, cookie: c }, body: new URLSearchParams({ pick: '1', ...f }).toString() })
  const [mine, theirs] = [await shown(a.gate), await shown(b.gate)]
  const from = w.pulls.length
  for (const f of [{ version: mine.version }, { ...mine, token: '' }, { ...mine, token: 'x' }, { ...mine, token: theirs.token }]) assert.equal((await press(a.gate, f)).status, 403, JSON.stringify(f))
  assert.match((await press(a.gate, { ...mine, version: '0' })).text, /Your list changed/)
  assert.equal(w.pulls.length, from)

  // Taken off the list while the newest code is still being fetched.
  const hook = join(w.remote, 'hooks/pre-receive')
  assert.ok(!existsSync(hook))
  const real = w.slowFetch(1500)
  const going = press(a.gate, mine)
  await w.fetching()
  assert.equal(w.cli('remove', '--data', w.data, a.email).code, 0)
  const said = await going
  real()
  assert.equal(said.status, 404)
  assert.equal(w.pulls.length, from)
  assert.doesNotMatch(w.git('branch', '--list'), /proteus\//)
  // The same press works for someone who is still on it.
  assert.match((await press(b.gate, theirs)).text, /<h1>Sent/)
  assert.equal(w.pulls.length, from + 1)
})

test('a request held open past a removal does nothing', async () => {
  const e = await editor('http')
  const id = JSON.parse(readFileSync(`${built}.manifest.json`, 'utf8')).id
  const body = JSON.stringify({ build: id })
  const s = net.connect(4710, '127.0.0.1')
  s.write(`POST /__live/api/state HTTP/1.1\r\nhost: ${w.app.slice(7)}\r\norigin: ${w.app}\r\ncookie: ${e.app}\r\ncontent-type: application/json\r\ncontent-length: ${body.length}\r\nconnection: close\r\n\r\n${body.slice(0, 5)}`)
  await new Promise((ok) => setTimeout(ok, 200))
  assert.equal(w.cli('remove', '--data', w.data, e.email).code, 0)
  s.write(body.slice(5))
  let text = ''
  for await (const c of s) text += c
  assert.match(text, /^HTTP\/1\.1 404/)
})

test('taking someone off says so, or says that it didn’t', async () => {
  const data = join(tmp, 'people')
  const run = (...a: string[]) => w.cli(a[0]!, '--data', data, ...a.slice(1))
  assert.equal(run('invite', '--gate-origin', gate, '--name', 'Ana', 'Ana@Example.com').code, 0)
  for (const wrong of ['anna@example.com', '', 'ana']) assert.notEqual(run('remove', wrong).code, 0, wrong)
  assert.match(run('people').out, /ana@example\.com/)
  assert.notEqual(w.cli('remove', '--data', `${data}-typo`, 'ana@example.com').code, 0)
  assert.ok(!existsSync(`${data}-typo`))
  const done = run('remove', ' ANA@example.com ')
  assert.equal(done.code, 0)
  assert.match(done.out, /Nobody can edit/)
})

test('a deploy that writes the editor build over the site while the gate runs', async () => {
  const site = join(tmp, 'site')
  const all = async () => Promise.all(['/', '/index.html', '/404.html', '/index.html.editor', ...readdirSync(join(built, 'assets')).map((f) => `/assets/${f}`)].map((p) => ask(`${app}${p}`, { headers: PAGE })))
  cpSync(built, site, { recursive: true })
  for (const a of await all()) assert.doesNotMatch(a.text, SIGNS)
  cpSync(join(site, 'index.html.editor'), join(site, '404.html'))
  renameSync(join(site, 'index.html.editor'), join(site, 'index.html'))
  for (const a of await all()) assert.doesNotMatch(a.text, SIGNS)
  rmSync(site, { recursive: true })
  cpSync(join(web, 'dist'), site, { recursive: true })
  writeFileSync(join(site, '.env'), 'SECRET=1')
  assert.match((await ask(`${app}/`, { headers: PAGE })).text, /id="root"/)
})

test('files with a dot in front are never served', async () => {
  for (const p of ['/.env', '/.well/x.txt', '/assets/../.env']) assert.doesNotMatch((await ask(`${app}${p}`)).text, /SECRET/, p)
})

test('the API behind it hears only what a visitor may say', async () => {
  const e = await editor()
  const last = async (path: string, headers: Record<string, string>) => {
    heard.length = 0
    const a = await ask(`${app}${path}`, { headers })
    return { a, req: heard[0] }
  }
  const { a, req } = await last('/api/x?y=1', { cookie: `theme=dark; ${e.app}; ${e.gate}`, 'x-forwarded-for': '10.0.0.1', 'x-real-ip': '10.0.0.1', forwarded: 'for=10.0.0.1', 'x-forwarded-user': 'admin', authorization: 'Bearer theirs' })
  assert.equal(a.text, 'from the API')
  assert.equal(req!.url, '/api/x?y=1')
  assert.equal(req!.headers.cookie, 'theme=dark')
  assert.equal(req!.headers.authorization, 'Bearer theirs')
  for (const h of ['x-forwarded-for', 'x-real-ip', 'forwarded', 'x-forwarded-user']) assert.ok(!(h in req!.headers), h)
  for (const p of ['/api/../admin', '/api/%2e%2e/admin', '/api/.%2E/admin', '/api/..%2fadmin', '/api/x\\..\\admin', '/apix']) assert.equal((await last(p, {})).req, undefined, p)
})

test('when the API fails or stalls, the site stays up and gives nothing away', async () => {
  const e = await editor()
  const big = await ask(`${app}/api/x`, { method: 'POST', body: 'x'.repeat(17 * 1024 * 1024) })
  assert.deepEqual([big.status, big.text], [413, ''])
  slow = true
  const held = Array.from({ length: 100 }, () => ask(`${app}/api/slow`).catch(() => undefined))
  await new Promise((ok) => setTimeout(ok, 300))
  const from = performance.now()
  assert.equal((await ask(`${app}/`, { headers: PAGE })).status, 200)
  assert.match((await ask(`${app}/`, { headers: { ...PAGE, cookie: e.app } })).text, SIGNS)
  assert.ok(performance.now() - from < 1000)
  upstream.closeAllConnections()
  slow = false
  for (const a of await Promise.all(held)) if (a) assert.ok([200, 502, 503].includes(a.status) && !/edit|changed|wrong/i.test(a.text), a.text)
})

test('it won’t start with addresses or builds that undo the rules', () => {
  const no = (more: Record<string, string>, why: RegExp) => assert.match(w.cli(...args({ data: join(tmp, 'other'), listen: '127.0.0.1:4714', ...more })).err, why, JSON.stringify(more))
  no({ 'gate-origin': app }, /one site/)
  no({ 'gate-origin': 'https://gate.example.com' }, /one site/)
  no({ 'gate-origin': 'https://app.example.com:8443' }, /one site/)
  no({ 'app-origin': 'http://app.example.com' }, /must use https/)
  no({ 'app-origin': 'http://app.localhost', listen: '0.0.0.0:4714' }, /must use https/)
  no({ 'app-origin': 'https://app.example.com/x' }, /no path/)
  const copy = (change: (dir: string) => void) => {
    const to = join(tmp, `editor-${people++}`)
    cpSync(w.editor, to, { recursive: true })
    cpSync(`${w.editor}.manifest.json`, `${to}.manifest.json`)
    change(to)
    return to
  }
  const manifest = (more: object) => (dir: string) => writeFileSync(`${dir}.manifest.json`, JSON.stringify({ ...JSON.parse(readFileSync(`${dir}.manifest.json`, 'utf8')), ...more }))
  no({ editor: copy(manifest({ dirty: true })) }, /uncommitted/)
  no({ editor: copy(manifest({ id: '' })) }, /different version/)
  no({ editor: copy(manifest({ commit: '0'.repeat(40) })) }, /isn't in this clone/)
  no({ editor: copy((d) => writeFileSync(join(d, '404.html'), 'x')) }, /a web server would show/)
  no({ editor: copy((d) => writeFileSync(join(d, 'assets/a.js.map'), '{}')) }, /a web server would show/)
  no({ editor: join(web, 'dist') }, /reading/)
})

test('nobody else on the machine can open the data folder’s parts, also where they could before', async () => {
  const old = join(w.data, 'lists')
  chmodSync(old, 0o755)
  w.cli('people', '--data', w.data)
  await w.restart()
  for (const f of readdirSync(w.data, { withFileTypes: true })) {
    const { mode } = statSync(join(w.data, f.name))
    assert.equal(mode & 0o077, 0, `${f.name} is ${(mode & 0o777).toString(8)}`)
  }
})

test('local mode signs in too, and can’t send', async () => {
  const data = join(tmp, 'local')
  const p = spawn(gateBinary, ['local', '--repo', root, '--editor', built, '--overlay', join(root, 'packages/overlay/dist/overlay.js'), '--data', data, '--port', '4715'], { stdio: ['ignore', 'pipe', 'pipe'] })
  const link = await new Promise<string>((ok) => {
    let text = ''
    p.stdout!.on('data', (d) => ((text += d), text.includes('minutes') && ok(/http\S+/.exec(text)![0])))
  })
  await new Promise<void>((ok) => setTimeout(ok, 200))
  const [here, own] = ['http://localhost:4715', 'http://127.0.0.1:4715']
  assert.equal((await send(`${here}/`, { headers: PAGE })).status, 404)
  const me = await signIn(send, { app: here, gate: own }, link)
  assert.match((await send(`${here}/`, { headers: { ...PAGE, cookie: me.app } })).text, SIGNS)
  const id = JSON.parse(readFileSync(`${built}.manifest.json`, 'utf8')).id
  const state = JSON.parse((await send(`${here}/__live/api/state`, { method: 'POST', headers: { cookie: me.app, origin: here, 'content-type': 'application/json' }, body: JSON.stringify({ build: id }) })).text).state
  assert.deepEqual([state.local, state.send], [true, null])
  const mark = `${(JSON.parse(readFileSync(`${built}.manifest.json`, 'utf8')).files as string[]).findIndex((f) => f.endsWith('routes/index.tsx'))}.0`
  const api = async (op: string, body: object) => JSON.parse((await send(`${here}/__live/api/${op}`, { method: 'POST', headers: { cookie: me.app, origin: here, 'content-type': 'application/json' }, body: JSON.stringify({ build: id, ...body }) })).text)
  const [{ at }] = (await api('inspect', { marks: [mark], texts: ['Todays jobs'] })).texts
  await api('change', { edit: { kind: 'words', at, from: 'Todays jobs', to: 'Mine' }, route: '/', version: state.version })
  const first = (await send(`${own}/`, { headers: { ...PAGE, cookie: me.gate } })).text
  assert.match(first, /is now “Mine”/)
  assert.doesNotMatch(first, /href="\/send"/)
  assert.notEqual(w.cli('remove', '--data', join(tmp, 'data'), 'you@localhost').code, 0)
  p.kill()
})
