// A sign-in that ran out leaves a card that says so. One that was ended leaves nothing, at once.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { at, change, Ev, open, page, win } from './kit.ts'

const minutes = (n: number) => n * 60_000
/** Nothing that edits: no toolbar, no outline, and a tap does what the app wants. */
async function cannotEdit(o: Awaited<ReturnType<typeof open>>) {
  for (const q of ['.bar', '.pop', '.toast', 'textarea', '.sheet[open]']) assert.ok(!o.has(q), `${q} is still there`)
  const before = o.g.calls.length
  let heard = false
  o.h1.addEventListener('click', () => (heard = true))
  await o.tap(o.h1)
  o.h1.removeEventListener('click', () => {})
  assert.ok(heard, 'the app gets its own taps back')
  assert.deepEqual(o.g.calls.slice(before), [])
}

test('runs out by this page’s own clock: one card, and the words that weren’t saved', async () => {
  const o = await open({ state: { changes: [change({ from: 'x', to: 'y' }), change({ id: 2, from: 'v', to: 'w' })], left: 900, idle: 1800 } })
  await o.tap(o.h1)
  await o.type('Half a sentence')
  await o.wait(minutes(15) + 5000)
  const card = o.$('.card')
  assert.match(card.textContent, /^You’ve been signed out/)
  assert.match(card.textContent, /Your 2 changes are saved\./)
  assert.match(card.textContent, /Half a sentence/)
  at(o.$('#card-h'))
  assert.equal(o.button('Sign in again').href, 'http://gate/')
  assert.equal(page.reloads, 0)
  await cannotEdit(o)
  await o.press('Show the normal site')
  assert.equal(page.reloads, 1)
})

test('the gate notices first, once the time is up: the same card, and no sudden reload', async () => {
  const o = await open({ state: { left: 900 } })
  await o.tap(o.h1)
  await o.wait(minutes(15) - 2250)
  assert.ok(o.has('.pop'))
  o.g.gone = true
  o.g.end()
  await o.wait(50)
  assert.ok(o.has('.card'))
  assert.equal(page.reloads, 0)
  await cannotEdit(o)
})

test('the clock runs out with no network: nothing can be edited either', async () => {
  const o = await open({ state: { left: 700 } })
  o.g.offline = true
  await o.wait(minutes(12))
  assert.ok(o.has('.card'))
  await cannotEdit(o)
})

test('the gate is asked, and never answers: still nothing can be edited', async () => {
  const first = { version: 1, name: 'Ana', changes: [], sends: [], looks: [], send: null, local: false, left: 30 }
  const answers = [Promise.resolve(first)]
  const o = await open({ gate: { state: () => answers.shift() ?? new Promise(() => {}) } })
  await o.wait(40_000)
  assert.ok(o.has('.card'))
  await cannotEdit(o)
})

test('ended before its time, by being removed or signed out elsewhere: gone at once, and the page loads again', async () => {
  const o = await open({ state: { left: 900 } })
  await o.tap(o.h1)
  await o.type('Half a sentence')
  o.g.gone = true
  o.g.end()
  await o.wait(50)
  assert.equal(o.host(), null)
  assert.equal(page.reloads, 1)
  // Nothing brings it back: not a dialog opening in the app, not coming back to the tab.
  const d = o.h1.parentNode.childNodes[1]
  d.localName = 'dialog'
  d.showModal()
  await o.back()
  assert.equal(o.host(), null)
  assert.equal(page.reloads, 1)
})

test('a refused step before the time is up ends it the same way', async () => {
  const o = await open({ state: { left: 900 } })
  o.g.gone = true
  await o.tap(o.h1)
  assert.equal(o.host(), null)
  assert.equal(page.reloads, 1)
})

test('work in another window puts the end off', async () => {
  const o = await open({ state: { left: 700 } })
  o.g.lasts(1700)
  await o.wait(minutes(13))
  assert.ok(!o.has('.card'))
  assert.ok(o.has('.bar'))
})

test('signing in again brings back what was open, with the words in it', async () => {
  const o = await open({ state: { left: 20 } })
  await o.tap(o.h1)
  await o.type('Half a sentence')
  await o.wait(30_000)
  assert.ok(o.has('.card'))
  // The gate says so too, a moment later. That's no news.
  o.g.end()
  await o.wait(50)
  assert.ok(o.has('.card'))
  await o.back()
  assert.ok(o.has('.card'), 'still signed out')
  o.g.lasts(1800)
  await o.back()
  assert.ok(!o.has('.card'))
  assert.equal(o.fields()[0].value, 'Half a sentence')
  // The watch for being removed is on again.
  o.g.gone = true
  o.g.end()
  await o.wait(50)
  assert.equal(o.host(), null)
})

test('someone else signing in gets a fresh page', async () => {
  const o = await open({ state: { left: 20 } })
  await o.tap(o.h1)
  await o.type('Private')
  await o.wait(30_000)
  o.g.lasts(1800)
  o.g.s.name = 'Bo'
  await o.back()
  assert.equal(page.reloads, 1)
  assert.ok(!o.has('.pop'))
})

for (const [what, go, part] of [
  ['nothing', async () => {}, '.toast'],
  ['a box', (o: any) => o.tap(o.h1), '.pop'],
  ['the list', (o: any) => o.press('Changes'), '.sheet'],
  ['the words on the page', (o: any) => o.press('Words'), '.sheet'],
  ['a request', (o: any) => o.press('Ask'), '.pop'],
] as const) {
  test(`the warning shows with ${what} open`, async () => {
    const o = await open({ state: { left: 660, idle: 7200 } })
    await go(o)
    assert.doesNotMatch(o.$('.root').textContent, /signed out soon/)
    await o.wait(minutes(2))
    assert.match(o.$(part).textContent, /You’ll be signed out soon\./)
    const [b] = o.$(part).querySelectorAll('a, button').filter((x: any) => x.textContent === 'Stay signed in')
    assert.equal(b.localName, 'a', 'only signing in again helps here')
  })
}

test('when only the idle time is short, one press keeps them signed in with nothing opened', async () => {
  const o = await open({ state: { left: 1800, idle: 1800 } })
  await o.wait(minutes(21))
  const b = o.button('Stay signed in')
  assert.equal(b.localName, 'button')
  o.g.lasts(1800)
  await o.press('Stay signed in')
  assert.equal(o.g.calls.at(-1), 'state')
  assert.ok(!o.has('.soon'))
})

test('typing counts as work, once a minute at most. An open page doesn’t', async () => {
  const o = await open()
  await o.press('Ask')
  const work = () => o.g.calls.filter((c) => c === 'state').length
  const before = work()
  await o.wait(minutes(5))
  assert.equal(work(), before)
  for (let i = 0; i < 20; i++) {
    await o.type(`word ${i}`)
    await o.wait(6000)
  }
  assert.equal(work() - before, 2)
  assert.equal(o.fields()[0].value, 'word 19')
})

test('waiting for a request doesn’t count as work', async () => {
  const o = await open({ state: { asks: [{ id: 90, text: 'x', route: '/', step: 'working', note: '', files: 0, sent: null }] } })
  const before = o.g.calls.filter((c) => c === 'state').length
  await o.wait(10_000)
  assert.ok(o.g.calls.includes('watch'))
  assert.equal(o.g.calls.filter((c) => c === 'state').length, before)
})

test('a page brought back from the browser’s memory asks again before anything works', async () => {
  const o = await open({ state: { left: 900 } })
  o.g.gone = true
  win.dispatchEvent(new Ev('pageshow', { persisted: true }))
  await o.wait(50)
  assert.equal(o.host(), null)
})
