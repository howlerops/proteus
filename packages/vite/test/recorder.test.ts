// The recorder on a stand-in page: what it keeps, and that the app never notices it.
import assert from 'node:assert/strict'
import { beforeEach, test } from 'node:test'

const g = globalThis as any
const listeners: [string, (e: any) => void][] = []
class El {
  localName: string
  constructor(name: string) {
    this.localName = name
  }
  closest() {
    return this.localName === 'span' ? new El('button') : null
  }
}
class Xhr extends EventTarget {
  status = 0
  responseType = ''
  responseText = ''
  getResponseHeader = () => 'application/json'
  open() {}
  send() {}
}
let answer: () => Promise<Response>
const logged: unknown[][] = []
const real = { ...console }
const { record, shape, shapes } = await import('../recorder.js' as string)

const fire = (type: string, e: object = {}) => listeners.filter(([t]) => t === type).forEach(([, f]) => f(e))
const wait = () => new Promise((ok) => setTimeout(ok, 5))
const press = (el: unknown, ...above: unknown[]) => fire('click', { composedPath: () => [el, ...above] })
const json = (v: unknown, status = 200) => async () => Response.json(v, { status })
let about: string[][]
let rec: any
let heard: any[]

beforeEach(() => {
  listeners.length = logged.length = 0
  about = []
  heard = []
  for (const k of ['debug', 'log', 'info', 'warn', 'error'] as const) console[k] = (...a: unknown[]) => void logged.push(a)
  Xhr.prototype.open = () => {}
  Xhr.prototype.send = () => {}
  g.document = { querySelectorAll: () => [] }
  g.location = { pathname: '/jobs', href: 'https://app.test/jobs', origin: 'https://app.test' }
  Object.assign(g, {
    Element: El, XMLHttpRequest: Xhr, ErrorEvent: class {},
    addEventListener: (t: string, f: any) => void listeners.push([t, f]),
    history: { pushState: (_: any, __: string, to: string) => void (g.location.pathname = to), replaceState() {} },
    fetch: () => answer(),
  })
  rec = record({ place: () => ['4.1'], about: (names: string[]) => (about.push(names), []), owners: () => '\n    at JobsPage (x.js:1:2)' })
  rec.on((e: any) => heard.push(e))
})
test.after(() => void Object.assign(console, real))

const crash = (error: unknown, message = '') => fire('error', Object.assign(new g.ErrorEvent(), { error, message }))

test('says what kind a value is, and never the value', () => {
  assert.equal(shape({ id: 'j-1', customer: null, late: true, days: 0, note: '', n: NaN, at: new Date() }), '{id: string, customer: null, late: boolean, days: 0, note: "", n: NaN, at: Date}')
  assert.equal(shape([{ id: 1, tag: 'x' }, { id: 2 }, { id: 3, tag: null }]), '[3 × {id: number, tag?: string | null}]')
  assert.equal(shapes([[], [1, 2]]), '[0 to 2 × number]')
  // A name that isn't one may be somebody's: an address as a key.
  assert.equal(shape({ 'ines@bikes.test': 1 }), '{…: number}')
  assert.match(shape(Object.fromEntries(Array.from({ length: 80 }, (_, i) => [`u${i}`, i + 1]))), /^\{80 keys: number\}$/)
})

test('a shape stays small for something huge, something endless and something that throws', () => {
  const round: any = { name: 'x' }
  round.self = round
  assert.match(shape(round), /^\{name: string, self: /)
  assert.ok(shape(Array.from({ length: 1e5 }, () => ({ a: { b: [1, 2] } }))).length < 200)
  assert.equal(shape({ get bad() { throw new Error('no') } }), '{bad: undefined}')
})

test('an error is kept once, with the parts of the app in it', () => {
  const e = new TypeError("Cannot read properties of null (reading 'name')")
  e.stack = 'TypeError: x\n    at JobRow (https://app.test/a.js:1:2)\n    at async load (https://app.test/a.js:3:4)'
  console.error('The above error occurred in the <JobRow> component', e)
  crash(e)
  assert.equal(heard.length, 1)
  assert.equal(heard[0].how, 'caught, and logged')
  assert.deepEqual(about[0], ['JobRow', 'load', 'JobsPage'])
  assert.equal(logged.length, 1, 'the console still gets it')
})

test('hears of a promise nobody waited for, and of errors that are only words', () => {
  fire('unhandledrejection', { reason: { code: 7 } })
  crash(undefined, 'Uncaught boom')
  assert.deepEqual(heard.map((e) => e.error.message), ['{code: number}', 'Uncaught boom'])
})

test('keeps quiet about what isn’t the app’s, or isn’t an error', () => {
  const foreign = new Error('x')
  foreign.stack = 'Error: x\n at f (chrome-extension://abc/x.js:1:1)'
  for (const e of [foreign, new DOMException('stopped', 'AbortError'), new Error('ResizeObserver loop completed with undelivered notifications.')]) crash(e)
  fire('error', { target: 'an image' })
  assert.deepEqual(heard, [])
})

test('notes what people press, but not in the editor or while editing', () => {
  press(new El('span'))
  press(new El('button'), new El('live-edit'))
  rec.presses = false
  press(new El('a'))
  assert.deepEqual(rec.all().map((e: any) => [e.kind, e.what, e.tag, e.mark]), [['did', 'pressed', 'button', '4.1']])
  g.history.pushState(null, '', '/reports')
  assert.equal(rec.all().at(-1).to, '/reports')
})

test('a request is kept with its answer, and the app gets the same one', async () => {
  answer = json({ data: { jobs: [] } })
  const res = await fetch('/graphql', { method: 'post', body: '{"query":"query Jobs { jobs }"}' })
  assert.deepEqual(await res.json(), { data: { jobs: [] } })
  await wait()
  const [e] = rec.all()
  assert.deepEqual([e.method, e.to.pathname, e.status, e.answer, e.bad], ['POST', '/graphql', 200, '{"data":{"jobs":[]}}', false])
  assert.deepEqual(heard, [])
})

test('a request that failed is heard of: no answer, a broken server, an error in a good answer', async () => {
  answer = () => Promise.reject(new TypeError('Failed to fetch'))
  await assert.rejects(fetch('/a'), /Failed to fetch/)
  answer = json({}, 503)
  await fetch('/b')
  answer = json({ errors: [{ message: 'no' }] })
  await fetch('/c')
  answer = json({}, 404)
  await fetch('/d')
  answer = () => Promise.reject(new DOMException('', 'AbortError'))
  await fetch('/e').catch(() => {})
  await wait()
  assert.deepEqual(heard.map((e) => e.to.pathname), ['/a', '/b', '/c'])
})

test('the older way of asking is kept too', () => {
  const x = new Xhr() as any
  x.open('GET', '/old')
  x.send()
  Object.assign(x, { status: 500, responseText: '{"why":"x"}' })
  x.dispatchEvent(new Event('loadend'))
  assert.deepEqual([heard[0].method, heard[0].status, heard[0].answer], ['GET', 500, '{"why":"x"}'])
})

test('leaves out its own requests and the app’s scripts', async () => {
  answer = json({})
  for (const u of ['/__live/state', '/assets/index.js', 'data:application/json,{}']) await fetch(u)
  await wait()
  assert.deepEqual(rec.all(), [])
})

test('only the last things are kept', () => {
  for (let i = 0; i < 300; i++) console.log(`line ${i}`)
  assert.equal(rec.all().length, 120)
  assert.equal(rec.all().at(-1).text, 'line 299')
  console.log('x'.repeat(1e6), { secret: 'y' })
  assert.ok(rec.all().at(-1).text.length < 2100)
})

test('nothing that goes wrong in here reaches the app', () => {
  rec.on(() => { throw new Error('mine') })
  const trap = new Proxy({}, { get() { throw new Error('mine') }, ownKeys() { throw new Error('mine') }, getPrototypeOf() { throw new Error('mine') } })
  console.error('x', trap)
  crash(trap)
  press(trap)
  crash(new Error('theirs'))
  assert.equal(heard.at(-1).error.message, 'theirs')
})

test('what was in a request is still known after 120 more things', async () => {
  answer = json({ name: 'Will Young', login: 'wyoung' })
  await fetch('/me?as=Sandra')
  await wait()
  for (let i = 0; i < 300; i++) console.log('x')
  assert.ok(!rec.all().some((e: any) => e.kind === 'asked'))
  const { names, logins, unsure } = rec.told()
  assert.deepEqual([names.has('Will'), names.has('Sandra'), logins.has('wyoung'), unsure], [true, true, true, false])
})

test('forms are looked at, and what can’t be is said', async () => {
  answer = json({})
  const form = new FormData()
  form.set('owner', 'Will')
  await fetch('/a', { method: 'POST', body: form })
  await fetch('/b', { method: 'POST', body: new URLSearchParams({ q: 'Sandra' }) })
  await wait()
  assert.deepEqual([rec.told().names.has('Will'), rec.told().names.has('Sandra'), rec.told().unsure], [true, true, false])
  await fetch('https://app.test/c', { method: 'POST', body: new Blob(['x']) })
  assert.equal(rec.told().unsure, true)
})

test('what was typed is known after the field is gone, and a password isn’t kept', () => {
  const type = (value: string, more = {}) => fire('input', { composedPath: () => [Object.assign(new El('input'), { value, ...more })] })
  type('Will')
  type('Hunter', { type: 'password' })
  const { names } = rec.told()
  assert.deepEqual([...names], ['Will'])
})

test('a failure that nobody looks after is still one', async () => {
  const lost: unknown[] = []
  const hear = (e: unknown) => void lost.push(e)
  // The test runner listens too, and would call it a failure of this test.
  const others = process.listeners('unhandledRejection')
  process.removeAllListeners('unhandledRejection')
  process.on('unhandledRejection', hear)
  answer = () => Promise.reject(new TypeError('Failed to fetch'))
  void fetch('/a')
  await wait()
  process.off('unhandledRejection', hear)
  for (const f of others) process.on('unhandledRejection', f)
  assert.equal(lost.length, 1)
})

test('an endless answer is let go, and ends when the app is done with it', async () => {
  let [given, over] = [0, false]
  const endless = () => new ReadableStream({ pull: (c) => void (c.enqueue(new Uint8Array(64 * 1024)), given++), cancel: () => void (over = true) }, { highWaterMark: 0 })
  answer = async () => new Response(endless(), { headers: { 'content-type': 'application/json' } })
  const res = await fetch('/stream')
  await new Promise((ok) => setTimeout(ok, 50))
  assert.ok(given > 5 && given < 30, `${given} pieces`)
  assert.equal(rec.told().unsure, true)
  await res.body!.cancel()
  assert.equal(over, true)
})

test('one that is used again is told once each time', () => {
  const x = new Xhr() as any
  for (const status of [200, 200, 500]) {
    x.open('GET', '/old')
    x.send()
    Object.assign(x, { status, responseText: '{}' })
    x.dispatchEvent(new Event('loadend'))
  }
  assert.deepEqual([rec.all().map((e: any) => e.status), heard.length], [[200, 200, 500], 1])
})

test('logging something large costs next to nothing', () => {
  const big = Array.from({ length: 300 }, (_, i) => Object.fromEntries(Array.from({ length: 300 }, (_, k) => [`k${i}_${k}`, k])))
  const from = performance.now()
  console.log(big)
  assert.ok(performance.now() - from < 200, `${performance.now() - from} ms`)
})

test('an answer of a kind that can’t be told is said to be there, and a picture isn’t', async () => {
  for (const [type, unsure] of [['image/png', false], ['application/octet-stream', true]] as const) {
    answer = async () => new Response('Mark Bell', { headers: { 'content-type': type } })
    await fetch('/x')
    await wait()
    assert.equal(rec.told().unsure, unsure, type)
  }
})

test('an answer that is still arriving counts as not looked at', async () => {
  let more: ReadableStreamDefaultController
  answer = async () => new Response(new ReadableStream({ start: (c) => void (more = c) }), { headers: { 'content-type': 'application/json' } })
  const res = await fetch('/x')
  await wait()
  assert.deepEqual([rec.all().at(-1).status, rec.told().unsure], [200, true])
  more!.enqueue(new TextEncoder().encode('{}'))
  more!.close()
  await res.text()
  await wait()
  assert.equal(rec.told().unsure, false)
})

test('a stream can be ended by the app without a long wait', async () => {
  answer = async () => new Response(new ReadableStream({ start: (c) => c.enqueue(new Uint8Array(3)) }), { headers: { 'content-type': 'text/plain' } })
  const res = await fetch('/x')
  const from = performance.now()
  await res.body!.cancel()
  assert.ok(performance.now() - from < 900, `${performance.now() - from} ms`)
})

test('what was typed over is still known', () => {
  const el = new El('input')
  for (const value of ['Mar', 'Mark', '', 'x']) fire('input', { composedPath: () => [Object.assign(el, { value })] })
  assert.ok(rec.told().names.has('Mark'))
})

test('a request that was stopped for a reason of the app’s own isn’t a failure', async () => {
  const c = new AbortController()
  answer = () => Promise.reject('unmounted')
  c.abort('unmounted')
  await fetch('/x', { signal: c.signal }).catch(() => {})
  assert.deepEqual(heard, [])
})
