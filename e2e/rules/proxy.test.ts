// The way through to the app's API, held up on purpose. One visitor's slowness is theirs alone.
import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import http from 'node:http'
import net from 'node:net'
import { after, before, test } from 'node:test'
import { type World, world } from '../fixture.ts'
import { type Answer, send } from './client.ts'

const big = randomBytes(12 * 1024 * 1024)
let upstream: http.Server
let w: World
const heard: { url: string; size: number }[] = []
const waiting: http.ServerResponse[] = []
before(async () => {
  upstream = http.createServer(async (req, res) => {
    let size = 0
    for await (const c of req) size += (c as Buffer).length
    heard.push({ url: req.url!, size })
    if (req.url === '/api/big') return void res.writeHead(200, { 'content-type': 'application/octet-stream' }).end(big)
    if (req.url === '/api/wait') return void waiting.push(res)
    if (req.url === '/api/move') return void res.writeHead(302, { location: '/elsewhere', 'set-cookie': ['a=1', 'b=2'] }).end()
    if (req.url === '/api/events') return (res.writeHead(200, { 'content-type': 'text/event-stream' }), res.write('data: first\n\n'), void waiting.push(res))
    res.end('small')
  })
  await new Promise<void>((ok) => upstream.listen(0, '127.0.0.1', ok))
  w = await world({ port: 4775, args: ['--proxy', `/api=http://127.0.0.1:${(upstream.address() as net.AddressInfo).port}`, '--proxy-body', '3'] })
})
after(() => {
  upstream.closeAllConnections()
  upstream.close()
  w.close()
})

const ask = (path: string, headers: Record<string, string> = {}, body?: string) => send(`${w.app}${path}`, { headers, ...(body === undefined ? {} : { method: 'POST', body }) })
const from = (n: number) => ({ 'x-forwarded-for': `10.9.9.9, 192.0.2.${n}` })
/** A request written by hand, whose sender then does nothing more. */
function stuck(head: string) {
  const s = net.connect(4775, '127.0.0.1')
  s.on('error', () => {})
  s.pause()
  s.write(`${head}\r\nhost: ${w.app.slice(7)}\r\n`)
  return s
}
const quick = async (go: () => Promise<Answer>) => {
  const at = performance.now()
  const a = await go()
  assert.ok(performance.now() - at < 1000, `${Math.round(performance.now() - at)} ms`)
  return a
}

test('a body may be as big as was said at the start, and no bigger', async () => {
  assert.equal((await ask('/api/x', {}, 'x'.repeat(2 * 1024 * 1024))).status, 200)
  heard.length = 0
  assert.equal((await ask('/api/x', {}, 'x'.repeat(3 * 1024 * 1024 + 1))).status, 413)
  // However much more it is, whoever sends it hears why.
  for (let i = 0; i < 5; i++) assert.equal((await ask('/api/x', {}, 'x'.repeat(30 * 1024 * 1024))).status, 413)
  assert.equal(heard.length, 0)
})

test('visitors who send slowly hold up nobody', async () => {
  heard.length = 0
  const slow = Array.from({ length: 100 }, () => {
    const s = stuck('POST /api/x HTTP/1.1')
    s.write('content-length: 1000\r\n\r\nx')
    return s
  })
  await new Promise((ok) => setTimeout(ok, 300))
  assert.equal((await quick(() => ask('/api/y', {}, 'hello'))).text, 'small')
  assert.deepEqual(heard, [{ url: '/api/y', size: 5 }], 'nothing half sent is passed on')
  for (const s of slow) s.destroy()
})

test('visitors who read slowly hold up nobody', async () => {
  const slow = Array.from({ length: 100 }, () => {
    const s = stuck('GET /api/big HTTP/1.1')
    s.write('\r\n')
    return s
  })
  await new Promise((ok) => setTimeout(ok, 1500))
  for (let i = 0; i < 5; i++) assert.equal((await quick(() => ask('/api/y'))).text, 'small')
  for (const s of slow) s.destroy()
})

test('one visitor can’t take every place', async () => {
  const held = Array.from({ length: 120 }, () => ask('/api/wait', from(1)).catch(() => undefined))
  await new Promise((ok) => setTimeout(ok, 500))
  assert.equal((await quick(() => ask('/api/y', from(2)))).text, 'small')
  assert.ok(waiting.length <= 64, `${waiting.length} at once`)
  // What they write in front of their own address changes nothing.
  assert.equal((await ask('/api/y', { 'x-forwarded-for': '192.0.2.2, 192.0.2.1' })).status, 503)
  for (let i = 0; i < 40 && waiting.length; i++) (waiting.splice(0).forEach((r) => r.end('late')), await new Promise((ok) => setTimeout(ok, 50)))
  const all = await Promise.all(held)
  assert.equal(all.filter((a) => a?.text === 'late').length, 64)
  assert.ok(all.every((a) => !a || [200, 503].includes(a.status)))
  assert.equal((await quick(() => ask('/api/y', from(1)))).text, 'small')
})

test('nor by hanging up each time', async () => {
  for (let i = 0; i < 120; i++) {
    const s = stuck('GET /api/wait HTTP/1.1')
    s.write('x-forwarded-for: 192.0.2.3\r\n\r\n')
    setTimeout(() => s.destroy(), 20)
  }
  await new Promise((ok) => setTimeout(ok, 500))
  assert.ok(waiting.length > 0 && waiting.length <= 64, `${waiting.length} at once`)
  assert.equal((await quick(() => ask('/api/y', from(4)))).text, 'small')
  for (let i = 0; i < 40 && waiting.length; i++) (waiting.splice(0).forEach((r) => r.end('late')), await new Promise((ok) => setTimeout(ok, 50)))
})

test('long answers arrive whole, and events as they happen', async () => {
  const got = await new Promise<Buffer>((ok, fail) => {
    http.get({ host: '127.0.0.1', port: 4775, path: '/api/big', headers: { host: w.app.slice(7) }, agent: false }, async (res) => {
      const all: Buffer[] = []
      for await (const c of res) all.push(c as Buffer)
      ok(Buffer.concat(all))
    }).on('error', fail)
  })
  assert.ok(got.equals(big))
  const first = await new Promise<string>((ok, fail) => {
    const req = http.get({ host: '127.0.0.1', port: 4775, path: '/api/events', headers: { host: w.app.slice(7) }, agent: false }, (res) => res.once('data', (d) => (ok(String(d)), req.destroy())))
    req.on('error', fail)
    req.setTimeout(3000, () => fail(new Error('nothing came')))
  })
  assert.equal(first, 'data: first\n\n')
  waiting.splice(0).forEach((r) => r.end())
})

test('a redirect and every cookie go to the visitor as they are', async () => {
  heard.length = 0
  const a = await ask('/api/move')
  assert.deepEqual([a.status, a.headers.location, a.headers['set-cookie']], [302, '/elsewhere', ['a=1', 'b=2']])
  assert.equal(heard.length, 1)
})
