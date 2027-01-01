// When something goes wrong on the page: who hears of it, what they can do, and what goes along.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { at, open } from './kit.ts'
import type { Entry, State } from '../src/types.ts'

const { op, shape, tell } = await import('../../vite/recorder.js' as string)
const g = globalThis as any
// The app's scripts, which is where its words come from.
g.performance.getEntriesByType = () => [{ name: 'http://app/assets/index.js' }]
g.location.href = 'http://app/'
g.fetch = async () => new Response('const customer = "Mark"; function JobRow(){} log("late")')
const copied: string[] = []
g.navigator.clipboard = { writeText: async (t: string) => void copied.push(t) }

const boom = (message = "Cannot read properties of null (reading 'customer')"): Entry => ({ at: 5, route: '/', kind: 'error', how: 'not caught', error: { name: 'TypeError', message, stack: '    at JobRow (a.js:1:1)' }, parts: [] })
const failed = (more: object = {}): Entry => ({ at: 5, route: '/', kind: 'asked', method: 'GET', to: new URL('http://app/customer'), status: 500, bad: true, ...more }) as Entry
const two = [{ id: 'teumi', name: 'Teumi' }, { id: 'claude', name: 'Claude Code' }]
function setup(state: Partial<State> = {}, before: Entry[] = [], on = true) {
  const all = [...before]
  const hear: ((e: Entry) => void)[] = []
  const recorder = { shape, op, told: () => tell(all), presses: true, all: () => [...all], on: (f: (e: Entry) => void) => void hear.push(f) }
  const happens = (e: Entry) => (all.push(e), (e.kind === 'error' || (e.kind === 'asked' && e.bad)) && hear.forEach((f) => f(e)))
  return open({ recorder, state: { errors: true, harnesses: two.slice(0, 1), ...state }, on }).then((t) => ({ ...t, recorder, happens, toast: () => t.$('.toast')?.textContent ?? '' }))
}

test('an error is told of, and can be fixed from there', async () => {
  const t = await setup()
  t.happens(boom())
  await t.wait()
  assert.match(t.toast(), /Something went wrong on this page\./)
  await t.press('Get it fixed')
  at(t.$('#f'))
  assert.match(t.$('.pop').textContent, /TypeError: Cannot read properties of null \(reading 'customer'\)/)
  // What's shown is what is sent, to the letter.
  const shown = t.$('.pop pre').textContent
  assert.match(shown, /JobRow/)
  await t.press('Ask for a fix')
  assert.ok(t.g.calls.includes('ask'))
  assert.equal(t.g.more!.report, shown)
  assert.equal(t.g.s.asks![0]!.text, 'Fix what went wrong on this page')
  assert.match(t.toast(), /^Working on it/)
})

test('nothing is sent before they press it, and closing the box sends nothing', async () => {
  const t = await setup()
  t.happens(boom())
  await t.wait()
  await t.press('Get it fixed')
  await t.press('Close')
  assert.ok(!t.g.calls.some((c) => /ask|report/.test(c)))
  assert.match(t.toast(), /Something went wrong/)
  await t.press('Dismiss')
  assert.doesNotMatch(t.toast(), /Something went wrong/)
})

test('the same error is told of once', async () => {
  const t = await setup()
  t.happens(boom('no customer 17'))
  await t.wait()
  await t.press('Dismiss')
  t.happens(boom('no customer 18'))
  await t.wait()
  assert.doesNotMatch(t.toast(), /Something went wrong/)
  t.happens(boom('another'))
  await t.wait()
  assert.match(t.toast(), /Something went wrong/)
})

test('what went wrong before the toolbar was there counts too, also when it’s off', async () => {
  const t = await setup({}, [boom()], false)
  assert.match(t.toast(), /Something went wrong/)
})

test('a request that fails is told of only if it doesn’t work soon after', async () => {
  const t = await setup()
  t.happens(failed())
  await t.wait(2000)
  assert.doesNotMatch(t.toast(), /Something went wrong/)
  t.happens(failed({ at: 9, status: 200, bad: false }))
  await t.wait(9000)
  assert.doesNotMatch(t.toast(), /Something went wrong/)
  t.happens(failed({ at: 11 }))
  await t.wait(9000)
  assert.match(t.toast(), /Something went wrong/)
})

test('a box that’s open is left alone', async () => {
  const t = await setup()
  await t.tap(t.h1)
  const was = t.$('.pop').textContent
  t.happens(boom())
  await t.wait()
  assert.equal(t.$('.pop').textContent, was)
})

test('any request can take along what happened, and only if they say so', async () => {
  const t = await setup()
  t.happens({ at: 1, route: '/', kind: 'log', level: 'log', text: 'late customer Ines Okafor' })
  await t.press('Ask')
  assert.ok(!t.has('.pop pre'))
  const box = t.$('.pop .check input')
  box.dispatchEvent(new (await import('./dom.ts')).Ev('change'))
  await t.wait()
  assert.match(t.$('.pop pre').textContent, /late customer …$/)
  await t.type('It is late')
  await t.press('Ask', t.$('.pop'))
  assert.match(t.g.more!.report!, /late customer …$/)
})

test('without errors switched on there is nothing of it', async () => {
  const t = await setup({ errors: false })
  t.happens(boom())
  await t.wait()
  assert.doesNotMatch(t.toast(), /Something went wrong/)
})

test('presses are not recorded while they edit', async () => {
  const t = await setup()
  assert.equal(t.recorder.presses, false)
  await t.press('Done')
  assert.equal(t.recorder.presses, true)
})

test('with no agent here it’s copied, for one of their own', async () => {
  const t = await setup({ ask: false, harnesses: undefined })
  t.happens(boom())
  await t.wait()
  await t.press('See what')
  assert.match(t.$('.pop').textContent, /Paste it to a coding agent that has this code/)
  await t.type('I opened a customer')
  await t.press('Copy it')
  assert.match(copied.at(-1)!, /^For your agent: I opened a customer\n[\s\S]*JobRow/)
  assert.ok(!t.g.calls.includes('ask'))
  // Copied is done: the words aren't lost by closing.
  await t.press('Close')
  assert.ok(!t.has('.pop'))
})

test('they pick who does it, and it’s remembered', async () => {
  const t = await setup({ harnesses: two })
  t.happens(boom())
  await t.wait()
  await t.press('Get it fixed')
  assert.equal(t.button('Teumi').getAttribute('aria-pressed'), 'true')
  await t.press('Claude Code')
  assert.equal(t.button('Claude Code').getAttribute('aria-pressed'), 'true')
  await t.press('Ask for a fix')
  assert.equal(t.g.more!.by, 'claude')
})

test('with one harness there is nothing to pick', async () => {
  const t = await setup()
  t.happens(boom())
  await t.wait()
  await t.press('Get it fixed')
  assert.ok(!t.has('.pop .who'))
})

test('it’s about the page it happened on, also when they’ve gone on', async () => {
  const t = await setup()
  t.happens({ ...boom(), route: '/jobs' } as Entry)
  await t.wait()
  g.location.pathname = '/customers/ines-okafor'
  await t.press('Get it fixed')
  await t.press('Ask for a fix')
  assert.deepEqual([t.g.s.asks![0]!.text, t.g.route], ['Fix what went wrong on this page', '/jobs'])
})

test('if what happened can’t be put together they can still ask', async () => {
  const t = await setup()
  t.recorder.told = () => { throw new Error('no') }
  t.happens(boom())
  await t.wait()
  await t.press('Get it fixed')
  assert.match(t.$('.pop').textContent, /couldn’t be put together/)
  await t.type('The list is empty')
  await t.press('Ask for a fix')
  assert.deepEqual([t.g.s.asks![0]!.text, t.g.more!.report], ['The list is empty', undefined])
})
