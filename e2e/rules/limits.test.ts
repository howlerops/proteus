// What a stranger can use up or find out without getting in, and what has to stay as it was when something goes wrong.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import net from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { gateBinary, type World, world } from '../fixture.ts'
import { type Provider, provider } from '../provider.ts'
import { type Answer, cookie, freshPass, send } from './client.ts'
import { editor, FORM, PAGE } from './people.ts'

const PORT = 4785
const tmp = mkdtempSync(join(tmpdir(), 'proteus-limits-'))
const sleep = (ms: number) => new Promise((ok) => setTimeout(ok, ms))
const heard: http.IncomingMessage[] = []
let p: Provider
let upstream: http.Server
let w: World
before(async () => {
  p = await provider(`http://gate.localhost:${PORT}/signin/back`)
  writeFileSync(join(tmp, 'secret'), p.secret)
  upstream = http.createServer((req, res) => {
    heard.push(req)
    if (req.url === '/api/quiet') return void (res.writeHead(200, { 'content-type': 'text/event-stream' }), res.flushHeaders())
    if (req.url === '/api/cookies') return void res.writeHead(200, { 'set-cookie': ['live=x; Path=/', 'theme=dark', '__Host-Http-live=x; Path=/'], connection: 'x-inner, close', 'x-inner': '1' }).end()
    res.end('small')
  })
  await new Promise<void>((ok) => upstream.listen(0, '127.0.0.1', ok))
  const api = `/api=http://127.0.0.1:${(upstream.address() as net.AddressInfo).port}`
  w = await world({ port: PORT, args: ['--proxy', api, '--oidc-issuer', p.issuer, '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, 'secret')] })
})
after(() => {
  upstream.closeAllConnections()
  upstream.close()
  w.close()
  p.close()
  rmSync(tmp, { recursive: true })
})

/** Sends this by hand, and says what came back within that time. */
const raw = (text: string, wait = 1000) => new Promise<string>((ok) => {
  let got = ''
  const s = net.connect(PORT, '127.0.0.1', () => s.write(text))
  const end = () => (s.destroy(), ok(got))
  const timer = setTimeout(end, wait)
  s.on('data', (d) => ((got += d), clearTimeout(timer), end())).on('error', end)
})
const from = (ip: string, c = '') => ({ ...PAGE, 'x-forwarded-for': ip, cookie: c })
const start = async (ip: string) => {
  const a = await send(`${w.gate}/signin/company`, { headers: from(ip) })
  return { trip: cookie(a), state: new URL(a.headers.location!).searchParams.get('state'), to: a.headers.location! }
}
const signIn = async (ip: string) => {
  const s = await start(ip)
  return send((await send(s.to)).headers.location!, { headers: from(ip, s.trip) })
}
const gateCookie = (a: Answer) => (a.headers['set-cookie'] ?? []).map((c) => c.split(';')[0]!).find((c) => c.startsWith('live-gate=')) ?? ''

test('one visitor who opens quiet streams and hangs up each time holds up nobody', async () => {
  heard.length = 0
  const one = () => new Promise<void>((ok) => {
    const s = net.connect(PORT, '127.0.0.1')
    s.on('error', () => ok()).on('close', () => ok()).on('data', () => setTimeout(() => s.destroy(), 10))
    s.write(`GET /api/quiet HTTP/1.1\r\nhost: ${w.app.slice(7)}\r\nx-forwarded-for: 192.0.2.1\r\n\r\n`)
    setTimeout(() => s.destroy(), 1000)
  })
  for (let i = 0; i < 4; i++) await Promise.all(Array.from({ length: 40 }, one))
  assert.ok(heard.length >= 32 && heard.length <= 33, `${heard.length} streams`)
  const t = Date.now()
  assert.equal((await send(`${w.app}/`, { headers: from('192.0.2.2') })).status, 200)
  assert.ok(Date.now() - t < 1000)
  upstream.closeAllConnections()
})

test('junk answers from one place reach the provider only so often, and keep nobody else out', async () => {
  w.invite('ana@example.com', 'Ana')
  p.user = { sub: 'ana', email: 'ana@example.com', email_verified: true }
  const swaps = p.swaps.length
  const junk = async (ip: string) => {
    const s = await start(ip)
    return send(`${w.gate}/signin/back?code=junk&iss=${encodeURIComponent(p.issuer)}&state=${s.state}`, { headers: from(ip, s.trip) })
  }
  const from0 = w.log().length
  for (let i = 0; i < 40; i++) await junk('192.0.2.5')
  // Two minutes, at worst.
  assert.ok(p.swaps.length - swaps <= 20, `${p.swaps.length - swaps} for one visitor`)
  for (let i = 0; i < 60; i++) await junk(`2001:db8:7:${(i * 256).toString(16)}::1`)
  assert.ok(p.swaps.length - swaps <= 60, `${p.swaps.length - swaps} with a block of homes`)
  assert.ok(gateCookie(await signIn('192.0.2.6')), 'someone else gets in')
  // Nor is the log theirs to fill.
  const s = await start('192.0.2.7')
  for (let i = 0; i < 80; i++) await send(`${w.gate}/signin/back?error=no&state=${s.state}`, { headers: from('192.0.2.7', s.trip) })
  await sleep(100)
  assert.ok(w.log().slice(from0).split('\n').length < 140, `${w.log().slice(from0).split('\n').length} lines`)
})

test('the app’s address answers a request that stops halfway the same way, whatever it’s for', async () => {
  const ask = (path: string, origin: string, more = '') => raw(`POST ${path} HTTP/1.1\r\nhost: ${w.app.slice(7)}\r\norigin: ${origin}\r\ncontent-length: 10\r\n${more}\r\n`)
  for (const more of ['', 'expect: 100-continue\r\n']) {
    const all = await Promise.all([ask('/__live/enter', w.gate, more), ask('/__live/enter', 'https://other.example', more), ask('/nothing', w.gate, more), ask('/__live/x', w.gate, more), ask('/', w.gate, more)])
    assert.equal(new Set(all).size, 1, JSON.stringify(all))
  }
})

test('on the gate’s address, a form from elsewhere isn’t waited for', async () => {
  for (const path of ['/signin', '/send']) {
    assert.match(await raw(`POST ${path} HTTP/1.1\r\nhost: ${w.gate.slice(7)}\r\norigin: https://other.example\r\ncontent-length: 10\r\n\r\n`), /^HTTP\/1.1 403/, path)
  }
})

test('the gate’s address doesn’t tell a stranger which app it’s for', async () => {
  for (const path of ['/', '/nothing', '/style.css', '/signin', '/send', '/signin/back']) {
    const a = await send(`${w.gate}${path}`, { headers: PAGE })
    assert.doesNotMatch(JSON.stringify(a), /app\.localhost/, path)
  }
  const own = await send(`${w.gate}/`, { headers: { ...PAGE, cookie: gateCookie(await signIn('192.0.2.8')) } })
  assert.ok(String(own.headers['content-security-policy']).includes(`form-action 'self' ${w.app};`))
})

test('the API hears nothing a visitor made up, and can’t touch an editor’s cookie', async () => {
  const last = async (path: string, init: Parameters<typeof send>[1] = {}) => {
    heard.length = 0
    const a = await send(`${w.app}${path}`, init)
    return { a, req: heard[0] }
  }
  const { req } = await last('/api/x', { headers: { x_forwarded_for: '10.0.0.1', 'x-original-uri': '/admin', 'x-client-ip': '10.0.0.1', connection: 'x-only-here', 'x-only-here': '1', 'x-else': '1' } })
  assert.equal(req!.headers['x-else'], '1')
  for (const h of ['x_forwarded_for', 'x-original-uri', 'x-client-ip', 'x-only-here']) assert.ok(!(h in req!.headers), h)
  for (const path of ['/api/..;/admin', '/api/%252e%252e/admin', '/api/%252e%252e%252fadmin']) assert.equal((await last(path)).req, undefined, path)
  assert.equal((await last('/api/100%25')).req!.url, '/api/100%25')
  assert.equal((await last('/api/x', { method: 'TRACE' })).req, undefined)
  const { a } = await last('/api/cookies')
  assert.deepEqual([a.headers['set-cookie'], a.headers['x-inner']], [['theme=dark'], undefined])
})

test('a second gate that can’t start changes nothing for the first', async () => {
  const mine = gateCookie(await signIn('192.0.2.9'))
  const was = readFileSync(join(w.data, 'company'), 'utf8')
  const overlay = join(import.meta.dirname, '../../packages/overlay/dist/overlay.js')
  const other = spawnSync(gateBinary, ['serve', '--repo', w.clone, '--editor', w.editor, '--overlay', overlay, '--data', w.data, '--listen', `127.0.0.1:${PORT}`, '--app-origin', w.app, '--gate-origin', w.gate], { encoding: 'utf8', timeout: 20_000 })
  assert.match(other.stderr, /something else is using port/)
  assert.equal(readFileSync(join(w.data, 'company'), 'utf8'), was)
  assert.match((await send(`${w.gate}/`, { headers: { ...PAGE, cookie: mine } })).text, /Hello, Ana/)
})

test('a list with a slip in it is left alone by every command, and whose account is whose with it', async () => {
  const file = join(w.data, 'people.json')
  const good = readFileSync(file, 'utf8')
  const bad = good.replace(/\]\s*$/, ',]')
  writeFileSync(file, bad)
  for (const args of [['people'], ['remove', 'ana@example.com'], ['invite', '--gate-origin', w.gate, '--name', 'Bob', 'bob@example.com']]) {
    const r = w.cli(args[0]!, '--data', w.data, ...args.slice(1))
    assert.notEqual(r.code, 0, args[0])
    assert.match(r.err, /people\.json can't be read/, args[0])
  }
  assert.equal(gateCookie(await signIn('192.0.2.10')), '')
  assert.equal(readFileSync(file, 'utf8'), bad)
  writeFileSync(file, good)
  assert.ok(gateCookie(await signIn('192.0.2.10')))
})

test('someone new with an old address finds nothing of the last one’s', async () => {
  const x = await world({ port: PORT + 1 })
  try {
    const old = await editor(x, 'role@example.com')
    await old.words('Todays jobs', 'My private note')
    const home = (script: string) => x.cli('as', '--data', x.data, 'role@example.com', '--', 'sh', '-c', script).out.trim()
    const where = home('echo secret > "$HOME/signin"; echo "$HOME"')
    assert.ok(existsSync(join(where, 'signin')))
    assert.equal(x.cli('remove', '--data', x.data, 'role@example.com').code, 0)
    assert.ok(!existsSync(where), 'the last one’s sign-in is gone')
    const next = await editor(x, 'role@example.com')
    assert.deepEqual((await next.api('state')).state.changes, [])
    assert.equal(home('ls -A "$HOME"'), '')
  } finally {
    x.close()
  }
})

test('a copied cookie that keeps asking for the editor gets nothing that outlives a sign-out', async () => {
  const x = await world({ port: PORT + 2 })
  try {
    for (let i = 0; i < 6; i++) {
      const token = new URL(x.invite('ana@example.com', 'Ana')).searchParams.get('token')
      const gate = cookie(await send(`${x.gate}/signin`, { method: 'POST', headers: { ...FORM, origin: x.gate }, body: `token=${token}` }))
      const passes = await Promise.all(Array.from({ length: 80 }, () => freshPass(send, x.gate, gate)))
      const got: string[] = []
      let done = false
      const thief = Array.from({ length: 8 }, async () => {
        for (let pass; !done && (pass = passes.pop()); ) {
          const c = cookie(await send(`${x.app}/__live/enter`, { method: 'POST', headers: { ...FORM, origin: x.gate }, body: `pass=${pass}` }))
          if (c) got.push(c)
        }
      })
      await sleep(20 + i * 5)
      assert.equal((await send(`${x.gate}/signout`, { method: 'POST', headers: { ...FORM, origin: x.gate, cookie: gate } })).status, 303)
      done = true
      await Promise.all(thief)
      for (const c of got) assert.doesNotMatch((await send(`${x.app}/`, { headers: { ...PAGE, cookie: c } })).text, /__live/)
    }
  } finally {
    x.close()
  }
})
