// The locked preview over plain HTTP: who gets in, for how long, and what never leaves it.
import assert from 'node:assert/strict'
import { cpSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { type World, world } from '../fixture.ts'
import { type Answer, send } from './client.ts'
import { editor, FORM } from './people.ts'

const root = join(import.meta.dirname, '../..')
const tmp = mkdtempSync(join(tmpdir(), 'proteus-preview-'))
/** As a current Chrome says it. */
const CHROME = { 'sec-ch-ua': '"Chromium";v="152", "Google Chrome";v="152", "Not A(Brand";v="8"' }
const TOP = { accept: 'text/html', ...CHROME, 'sec-fetch-dest': 'document', 'sec-fetch-site': 'none' }
const FRAME = { accept: 'text/html', ...CHROME, 'sec-fetch-dest': 'iframe' }

let w: World
let echo: http.Server
let answer: (req: http.IncomingMessage, body: string) => string = () => '{"data":{"jobs":[]}}'
const heard: http.IncomingMessage[] = []
before(async () => {
  echo = http.createServer(async (req, res) => {
    let body = ''
    for await (const c of req) body += c
    heard.push(req)
    res.writeHead(200, { 'content-type': 'application/json' }).end(answer(req, body))
  })
  await new Promise<void>((ok) => echo.listen(0, '127.0.0.1', ok))
  w = await world({ port: 4770, previewApi: `http://127.0.0.1:${(echo.address() as { port: number }).port}/graphql` })
  cpSync(join(root, 'e2e/attack'), join(tmp, 'build'), { recursive: true })
})
after(() => {
  w.close()
  echo.close()
  rmSync(tmp, { recursive: true })
})

const ticket = (a: Answer) => /__enter\?pass=([^"]+)"/.exec(a.text)?.[1]
/** Opens a preview the whole way, as a current Chrome does. */
async function opened() {
  const e = await editor(w)
  const at = w.preview(e.email, join(tmp, 'build'))
  const outer = () => send(at, { headers: { ...TOP, cookie: e.app } })
  const frame = await outer()
  assert.match(frame.text, /<iframe/)
  const pass = ticket(frame)!
  const enter = (p: string, more: object = {}) => send(`${w.locked}/__enter?pass=${p}`, { headers: { ...FRAME, ...more } })
  const into = await enter(pass)
  assert.equal(into.status, 303)
  const cookie = into.headers['set-cookie']![0]!.split(';')[0]!
  const inner = (more: object = {}, path = '/') => send(`${w.locked}${path}`, { headers: { ...FRAME, cookie, ...more } })
  assert.equal((await inner()).status, 200)
  return { ...e, at, outer, pass, enter, cookie, inner, set: into.headers['set-cookie']![0]! }
}

test('taking its owner off the list closes a preview, for good', async () => {
  const p = await opened()
  assert.equal(w.cli('remove', '--data', w.data, p.email).code, 0)
  assert.equal((await p.inner()).status, 401)
  assert.equal((await p.inner({}, '/attack.js')).status, 401)
  assert.doesNotMatch((await p.outer()).text, /iframe/)
  // Added back, with a session that works for everything else.
  const back = await editor(w, p.email)
  const again = await send(p.at, { headers: { ...TOP, cookie: back.app } })
  assert.deepEqual([again.status, /iframe/.test(again.text)], [404, false])
  assert.equal((await p.inner()).status, 401)
  // One of their own opens, so it was the old one that closed.
  assert.match((await send(w.preview(p.email, join(tmp, 'build')), { headers: { ...TOP, cookie: back.app } })).text, /<iframe/)
})

test('signing out closes it too, and so does time', async () => {
  const p = await opened()
  assert.equal((await send(`${w.gate}/signout`, { method: 'POST', headers: { ...FORM, origin: w.gate, cookie: p.gate } })).status, 303)
  assert.equal((await p.inner()).status, 401)
  const back = await editor(w, p.email)
  assert.equal((await send(p.at, { headers: { ...TOP, cookie: back.app } })).status, 404)

  const q = await opened()
  const file = join(w.data, 'previews', q.at.split('/').at(-1)!)
  const saved = JSON.parse(readFileSync(file, 'utf8')) as { ends: number }
  assert.ok(saved.ends <= Date.now() / 1000 + 2 * 3600 + 1)
  writeFileSync(file, JSON.stringify({ ...saved, ends: Math.floor(Date.now() / 1000) - 1 }))
  assert.equal((await q.inner()).status, 401)
  assert.equal((await q.outer()).status, 404)
})

test('it opens with a fresh ticket and nothing else', async () => {
  const p = await opened()
  for (const part of ['Path=/', 'HttpOnly', 'Secure', 'SameSite=None', 'Partitioned']) assert.ok(p.set.split('; ').includes(part), part)
  for (const [why, a] of [['used', await p.enter(p.pass)], ['made up', await p.enter('x'.repeat(43))], ['empty', await p.enter('')], ['a cookie as a ticket', await p.enter(p.cookie.split('=')[1]!)]] as const) assert.deepEqual([a.status, a.headers['set-cookie']], [410, undefined], why)
  assert.equal((await send(`${w.locked}/__enter`, { headers: FRAME })).status, 400)
  for (const cookie of ['', '__Host-live-preview=', '__Host-live-preview=x.y', p.app, p.gate, p.cookie.slice(0, -2), p.cookie.replace('preview=', 'other=')]) assert.equal((await send(`${w.locked}/`, { headers: { ...FRAME, cookie } })).status, 401, cookie)
  // The site's own cookie, or no sign-in, opens no frame.
  assert.equal((await send(p.at, { headers: TOP })).status, 200)
  assert.doesNotMatch((await send(p.at, { headers: TOP })).text, /iframe|__enter/)
  assert.doesNotMatch((await send(p.at, { headers: { ...TOP, cookie: (await editor(w)).app } })).text, /iframe|__enter/)
})

test('a browser that can’t lock it gets nothing, and neither does a tab of its own', async () => {
  const p = await opened()
  for (const ua of ['', '"Chromium";v="151"', '"Firefox";v="152"', '"Not A(Brand";v="999"', '"Chromium";v="x"']) {
    assert.equal((await p.inner({ 'sec-ch-ua': ua })).status, 403, ua)
    const fresh = ticket(await p.outer())!
    assert.equal((await p.enter(fresh, { 'sec-ch-ua': ua })).status, 403, ua)
    const outer = await send(p.at, { headers: { ...TOP, cookie: p.app, 'sec-ch-ua': ua } })
    assert.doesNotMatch(outer.text, /<iframe|__enter/)
    assert.match(outer.text, /You can only see this in Chrome or Edge, on a computer or an Android phone\./)
  }
  for (const dest of ['document', 'embed', 'object', 'frame', '']) assert.equal((await p.inner({ 'sec-fetch-dest': dest })).status, 403, dest)
  assert.equal((await p.inner({ origin: w.app })).status, 403)
})

test('it won’t start with a preview address that shares a domain', () => {
  const args = (preview: string) => ['serve', '--repo', w.remote, '--editor', w.editor, '--overlay', join(root, 'packages/overlay/dist/overlay.js'), '--data', join(tmp, 'data'), '--listen', '127.0.0.1:4771', '--app-origin', 'https://app.example.com', '--gate-origin', 'https://proteus.example.net', '--preview-origin', preview, '--preview-api', 'http://127.0.0.1:1', '--preview-token-file', join(tmp, 'none')]
  for (const bad of ['https://app.example.com', 'https://preview.example.com', 'https://preview.example.net', 'https://app.example.com:8443', 'https://PREVIEW.example.com']) assert.match(w.cli(...args(bad)).err, /one site/, bad)
})

test('the API’s token stays on the gate, even when the API says it back', async () => {
  const p = await opened()
  const ask = (query: string) => send(`${w.locked}/graphql`, { method: 'POST', headers: { cookie: p.cookie, origin: w.locked, 'content-type': 'application/json', 'sec-fetch-dest': 'empty', authorization: 'Bearer from-the-page' }, body: JSON.stringify({ query }) })
  heard.length = 0
  const fine = await ask('{ jobs { id } }')
  assert.deepEqual([fine.status, fine.text], [200, '{"data":{"jobs":[]}}'])
  assert.equal(heard[0]!.headers.authorization, 'Bearer sample-token')
  assert.equal(heard[0]!.headers.cookie, undefined)
  for (const say of [(r: http.IncomingMessage) => JSON.stringify({ errors: [{ message: `bad header: ${r.headers.authorization}` }] }), () => '{"data":{"me":"sample-token"}}', () => 'x sample-token', () => 'not json']) {
    answer = say
    const a = await ask('{ jobs { id } }')
    assert.doesNotMatch(a.text + JSON.stringify(a.headers), /sample-token/)
    assert.equal(a.status, 500)
  }
  answer = () => '{"data":{"jobs":[]}}'
  assert.equal((await ask('{ jobs { id } }')).status, 200)
})

test('looking again opens the same record, and old ones are cleared out', async () => {
  const e = await editor(w)
  const all = join(w.data, 'previews')
  const built = join(tmp, 'build')
  const one = w.preview(e.email, built)
  const before = readdirSync(all).length
  for (let i = 0; i < 3; i++) assert.equal(w.preview(e.email, built), one)
  assert.equal(readdirSync(all).length, before)
  // Someone else's, and another build, each have their own.
  const other = await editor(w)
  cpSync(built, join(tmp, 'second'), { recursive: true })
  assert.equal(new Set([one, w.preview(other.email, built), w.preview(e.email, join(tmp, 'second'))]).size, 3)
  w.cli('remove', '--data', w.data, other.email)
  const file = join(all, one.split('/').at(-1)!)
  writeFileSync(file, JSON.stringify({ ...JSON.parse(readFileSync(file, 'utf8')), ends: 1 }))
  const next = w.preview(e.email, built)
  assert.notEqual(next, one)
  const left = readdirSync(all).map((f) => JSON.parse(readFileSync(join(all, f), 'utf8')) as { owner: string; ends: number })
  assert.ok(left.every((l) => l.ends > Date.now() / 1000 && l.owner !== other.email), JSON.stringify(left))
})
