// What visitors are sent: kept, compressed and in parts like on any static server, and never mixed up
// with what an editor gets at the same address.
import assert from 'node:assert/strict'
import { createHash, randomBytes } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, statSync, utimesSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { brotliCompressSync, gunzipSync } from 'node:zlib'
import { type World, world } from '../fixture.ts'
import { type Answer, send } from './client.ts'
import { editor, PAGE, web } from './people.ts'

const SIGNS = /__LE|\/__live\/|data-le|live-edit/
let w: World
let film: Buffer
before(async () => {
  w = await world({ port: 4750 })
  film = randomBytes(9 * 1024 * 1024)
  // No letters in it, or one time in a few hundred it would spell one of the signs by chance.
  for (let i = 0; i < film.length; i++) film[i]! |= 0x80
  writeFileSync(join(w.site, 'film.mp4'), Buffer.concat([Buffer.from('\0\0\0\x20ftypisom', 'latin1'), film]))
  film = readFileSync(join(w.site, 'film.mp4'))
  for (const [root, name, said] of [[w.site, 'index.html', 'the shop desk'], [w.editor, 'index.html.editor', 'the shop desk /*__LE__*/']] as const) {
    mkdirSync(join(root, 'desk'))
    writeFileSync(join(root, 'desk', name), `<!doctype html><title>Desk</title><p>${said}`)
  }
})
after(() => w.close())

const get = (path: string, headers: Record<string, string> = {}, more: object = {}) => send(`${w.app}${path}`, { headers, ...more })
/** The same, with the bytes as they are. */
const bytes = (path: string, headers: Record<string, string> = {}, method = 'GET') =>
  new Promise<{ status: number; headers: http.IncomingHttpHeaders; body: Buffer }>((ok, fail) => {
    const req = http.request({ host: '127.0.0.1', port: 4750, path, method, headers: { host: w.app.slice(7), ...headers }, agent: false }, async (res) => {
      const all: Buffer[] = []
      try {
        for await (const c of res) all.push(c as Buffer)
        ok({ status: res.statusCode!, headers: res.headers, body: Buffer.concat(all) })
      } catch (e) {
        fail(e)
      }
    })
    req.on('error', fail)
    req.end()
  })
const script = () => `/assets/${readdirSync(join(w.site, 'assets')).find((f) => /^index-.*\.js$/.test(f))!}`
const tagOf = (a: { headers: http.IncomingHttpHeaders }) => a.headers.etag!

test('a visitor’s browser keeps what it has, and asks again for the rest', async () => {
  const js = await get(script())
  assert.equal(js.headers['cache-control'], 'public, max-age=31536000, immutable')
  for (const path of ['/', '/customers', '/film.mp4', '/worker.js']) assert.equal((await get(path, PAGE)).headers['cache-control'], 'no-cache', path)
  for (const path of ['/', '/customers', script(), '/film.mp4']) {
    const a = await bytes(path, PAGE)
    assert.equal(a.status, 200)
    for (const have of [tagOf(a), `W/${tagOf(a)}`, `"x", ${tagOf(a)}`, '*']) {
      const b = await bytes(path, { ...PAGE, 'if-none-match': have })
      assert.deepEqual([b.status, b.body.length, tagOf(b), b.headers['cache-control']], [304, 0, tagOf(a), a.headers['cache-control']], `${path} ${have}`)
    }
    assert.equal((await bytes(path, { ...PAGE, 'if-none-match': '"x"' })).status, 200)
  }
  // A name with a hash in it that isn't there gives the app's page to a browser. That must not be kept for a year.
  const gone = await get('/assets/gone-CQ8Grh5p.js', PAGE)
  assert.deepEqual([gone.status, gone.headers['cache-control'], /id="root"/.test(gone.text)], [200, 'no-cache', true])
  const missing = await get('/assets/gone-CQ8Grh5p.js')
  assert.deepEqual([missing.status, missing.headers['cache-control']], [404, 'no-cache'])
})

test('a new version is noticed, even with the same size and date', async () => {
  const file = join(w.site, 'note.txt')
  writeFileSync(file, 'one')
  const a = await get('/note.txt')
  const { atime, mtime } = statSync(file)
  writeFileSync(file, 'two')
  utimesSync(file, atime, mtime)
  const b = await get('/note.txt', { 'if-none-match': tagOf(a) })
  assert.deepEqual([b.status, b.text], [200, 'two'])
  writeFileSync(file, 'one')
  assert.equal(tagOf(await get('/note.txt')), tagOf(a), 'the tag says what it holds, so two machines agree')
})

test('text goes out compressed to those who take it', async () => {
  const path = script()
  const plain = await bytes(path)
  const file = readFileSync(join(w.site, path))
  assert.ok(plain.body.equals(file))
  const packed = await bytes(path, { 'accept-encoding': 'gzip, deflate, br' })
  assert.equal(packed.headers['content-encoding'], 'gzip')
  assert.equal(Number(packed.headers['content-length']), packed.body.length)
  assert.ok(packed.body.length < file.length / 2 && gunzipSync(packed.body).equals(file))
  assert.equal(tagOf(packed), `W/${tagOf(plain)}`)
  assert.equal((await bytes(path, { 'accept-encoding': 'gzip', 'if-none-match': tagOf(packed) })).status, 304)
  for (const a of [plain, packed]) assert.equal(a.headers.vary, 'accept-encoding')
  for (const no of ['br', 'gzip;q=0', '']) assert.equal((await bytes(path, { 'accept-encoding': no })).headers['content-encoding'], undefined, no)
  assert.equal((await bytes('/film.mp4', { 'accept-encoding': 'gzip' })).headers['content-encoding'], undefined)
})

test('big files come in parts, and whole when asked', async () => {
  const all = await bytes('/film.mp4')
  assert.ok(all.body.equals(film))
  assert.deepEqual([all.headers['content-type'], all.headers['accept-ranges'], Number(all.headers['content-length'])], ['video/mp4', 'bytes', film.length])
  const n = film.length
  for (const [ask, from, to] of [['bytes=0-1', 0, 1], ['bytes=100-', 100, n - 1], ['bytes=-5', n - 5, n - 1], [`bytes=${n - 2}-${n + 50}`, n - 2, n - 1], ['bytes=1000000-7000000', 1_000_000, 7_000_000]] as const) {
    const a = await bytes('/film.mp4', { range: ask })
    assert.deepEqual([a.status, a.headers['content-range'], Number(a.headers['content-length'])], [206, `bytes ${from}-${to}/${n}`, to - from + 1], ask)
    assert.ok(a.body.equals(film.subarray(from, to + 1)), ask)
  }
  const past = await bytes('/film.mp4', { range: `bytes=${n}-` })
  assert.deepEqual([past.status, past.headers['content-range']], [416, `bytes */${n}`])
  // Going on from the middle only counts for the very same file.
  assert.equal((await bytes('/film.mp4', { range: 'bytes=0-1', 'if-range': tagOf(all) })).status, 206)
  for (const other of ['"x"', `W/${tagOf(all)}`]) assert.equal((await bytes('/film.mp4', { range: 'bytes=0-1', 'if-range': other })).status, 200)
  const head = await bytes('/film.mp4', {}, 'HEAD')
  assert.deepEqual([head.status, head.body.length, Number(head.headers['content-length'])], [200, 0, n])
})

test('one address, two answers: neither can be taken for the other', async () => {
  const e = await editor(w)
  const mine = { ...PAGE, cookie: e.app }
  const own = readdirSync(join(w.editor, 'assets')).find((f) => /^index-.*\.js$/.test(f))!
  // The same name in both builds, as a part with none of the app's own code has.
  const shared = 'assets/vendor-Bm5L9jCq.js'
  writeFileSync(join(w.site, shared), 'export const a = 1\n')
  writeFileSync(join(w.editor, shared), '/*__LE__*/export const a = 1\n')
  for (const path of ['/', '/customers', '/desk/', `/${shared}`, `/assets/${own}`]) {
    const visitor = await bytes(path, PAGE)
    assert.doesNotMatch(visitor.body.toString(), SIGNS, path)
    const tag = tagOf(visitor)
    // Whatever a browser or cache still holds from before, someone editing gets all of theirs, with
    // nothing on it that could be asked about later.
    for (const h of [{}, { 'if-none-match': tag }, { 'if-none-match': '*' }, { 'if-modified-since': new Date(Date.now() + 1e6).toUTCString() }, { range: 'bytes=0-1' }, { range: 'bytes=0-1', 'if-range': tag }, { 'accept-encoding': 'gzip' }]) {
      const a = await bytes(path, { ...mine, ...h })
      const why = `${path} ${JSON.stringify(h)}`
      assert.equal(a.status, 200, why)
      assert.match(a.body.toString(), SIGNS, why)
      for (const k of ['etag', 'last-modified', 'expires', 'age', 'accept-ranges', 'content-range', 'content-encoding']) assert.ok(!(k in a.headers), `${why} ${k}`)
      assert.equal(a.headers['cache-control'], 'private, no-store')
      assert.equal(a.headers.vary, 'cookie')
      // Nor does a tag made from the editor's file mean anything to a visitor.
      const guess = createHash('sha256').update(a.body).digest().subarray(0, 15).toString('base64url')
      assert.equal((await bytes(path, { ...PAGE, 'if-none-match': `"${guess}"` })).status, 200)
    }
    assert.equal((await bytes(path, { ...PAGE, 'if-none-match': tag })).status, 304, 'and the visitor’s is still good')
  }
})

test('a cache that asks "is mine still good?" never mixes people up', async () => {
  // Keeps whatever may be kept, and checks again with the gate when told to, with the cookie of
  // whoever is asking. That is how a CDN does it.
  const kept = new Map<string, Answer>()
  const rules = (a: Answer) => String(a.headers['cache-control'] ?? '')
  const via = async (path: string, headers: Record<string, string>) => {
    const old = kept.get(path)
    if (old && /immutable/.test(rules(old))) return old
    const a = await get(path, { ...headers, ...(old ? { 'if-none-match': tagOf(old) } : {}) })
    if (a.status === 304) return old!
    if (!/no-store|private/.test(rules(a)) && a.status === 200) kept.set(path, a)
    return a
  }
  const e = await editor(w)
  const both = ['/', '/customers', '/desk/']
  for (let i = 0; i < 3; i++)
    for (const path of both) {
      assert.match((await via(path, { ...PAGE, cookie: e.app })).text, SIGNS, path)
      assert.doesNotMatch((await via(path, PAGE)).text, SIGNS, path)
      assert.ok(kept.has(path))
    }
  w.cli('remove', '--data', w.data, e.email)
  for (const path of both) assert.doesNotMatch((await via(path, { ...PAGE, cookie: e.app })).text, SIGNS, path)
})

test('nothing a visitor is sent says that there is a gate', async () => {
  const usual = ['accept-ranges', 'cache-control', 'connection', 'content-encoding', 'content-length', 'content-range', 'content-security-policy', 'content-type', 'date', 'etag', 'keep-alive', 'vary', 'x-content-type-options']
  for (const h of [{}, PAGE, { 'accept-encoding': 'gzip' }, { range: 'bytes=0-1' }, { cookie: 'live=nope' }, { 'if-none-match': '*' }] as Record<string, string>[])
    for (const path of ['/', script(), '/film.mp4', '/nothing', '/__live/overlay.js']) {
      const a = await bytes(path, h)
      assert.deepEqual(Object.keys(a.headers).filter((k) => !usual.includes(k)), [], path)
      if (a.headers.vary) assert.equal(a.headers.vary, 'accept-encoding')
    }
})

test('a folder’s address opens the page in it, in both builds', async () => {
  const e = await editor(w)
  for (const path of ['/desk/', '/desk', '/desk/index.html']) {
    assert.match((await get(path, PAGE)).text, /the shop desk$/, path)
    assert.match((await get(path, { ...PAGE, cookie: e.app })).text, /the shop desk \/\*__LE/, path)
  }
  for (const path of ['/desk/other', '/assets/', '/']) assert.match((await get(path, PAGE)).text, /id="root"/, path)
  assert.equal((await get('/assets/')).status, 404)
})

test('files stored compressed, and ones written over while they are being sent', async () => {
  const bad = readFileSync(join(w.editor, 'assets', readdirSync(join(w.editor, 'assets')).find((f) => /^routes-/.test(f))!))
  writeFileSync(join(w.site, 'assets/stored-CQ8Grh5p.js'), brotliCompressSync(bad))
  assert.equal((await get('/assets/stored-CQ8Grh5p.js')).status, 404)
  assert.equal((await get('/assets/stored-CQ8Grh5p.js')).status, 404)
  assert.equal(w.log().match(/NOT SERVED: .*stored-CQ8Grh5p\.js/g)?.length, 1, w.log())

  // Someone is watching the film when a deploy writes the editor's code over it, in place.
  const file = join(w.site, 'other.mp4')
  cpSync(join(w.site, 'film.mp4'), file)
  const seen: Buffer[] = []
  const end = await new Promise<string>((ok) => {
    http.get({ host: '127.0.0.1', port: 4750, path: '/other.mp4', headers: { host: w.app.slice(7) }, agent: false }, (res) => {
      res.once('readable', () => {
        const over = Buffer.alloc(film.length)
        for (let i = 0; i < over.length; i += bad.length) bad.copy(over, i)
        writeFileSync(file, over)
        res.on('data', (d: Buffer) => seen.push(d))
      })
      res.on('end', () => ok('end'))
      res.on('error', () => ok('cut off'))
    })
  })
  assert.equal(end, 'cut off')
  assert.doesNotMatch(Buffer.concat(seen).toString('latin1'), SIGNS)
  assert.equal((await get('/other.mp4')).status, 404)
})

test('the whole site swapped for the editor build, and back', async () => {
  const [good, away] = [w.site, `${w.site}-away`]
  const js = script()
  const before = await get(js)
  renameSync(good, away)
  cpSync(join(web, 'dist-live-edit'), good, { recursive: true })
  cpSync(join(good, 'index.html.editor'), join(good, 'index.html'))
  for (const path of ['/', js, ...readdirSync(join(good, 'assets')).map((f) => `/assets/${f}`)]) assert.doesNotMatch((await get(path, PAGE)).text, SIGNS, path)
  renameSync(good, `${good}-bad`)
  renameSync(away, good)
  assert.equal((await get(js, { 'if-none-match': tagOf(before) })).status, 304)
  assert.ok(existsSync(good))
})
