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
