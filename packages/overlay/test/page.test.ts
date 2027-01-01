import assert from 'node:assert/strict'
import { test } from 'node:test'
import { change, Ev, open, win } from './kit.ts'
import { Clock } from '../src/clock.ts'
import { pageName, say, spot } from '../src/page.ts'

test('pages are called by their name, not their address', () => {
  assert.deepEqual(['/', '/customers', '/sales-orders/1289', '/x/9f31ab20', '/55'].map(pageName), ['Home page', 'Customers page', 'Sales orders page', 'X page', '/55'])
})

test('a style change says which thing it is on', () => {
  const look = (c: object) => say(change({ kind: 'looks', look: 'Text size', from: 'None', to: 'Large', ...c }))
  assert.equal(look({}), 'Text size is now Large')
  assert.equal(look({ label: 'Ready' }), 'Text size of “Ready” is now Large')
  assert.equal(look({ label: 'Ready', to: 'None' }), 'Text size of “Ready” is taken off')
})

test('the box never covers what is being changed when there is room beside it', () => {
  const view = { width: 1280, height: 720 }
  for (const tall of [150, 240, 480])
    for (let top = 0; top < 680; top += 20)
      for (const [left, width] of [[20, 1240], [20, 300], [500, 300], [900, 360]] as const) {
        const r = { left, top, right: left + width, bottom: top + 32 }
        const s = spot(r, 320, tall, view)
        const where = JSON.stringify({ r, tall, s })
        assert.ok(s.top >= 12 && s.left >= 12 && s.left + 320 <= 1268, `off the screen: ${where}`)
        assert.ok(s.top + s.height <= 640, `over the toolbar: ${where}`)
        assert.ok(s.height >= 140, `too low to use: ${where}`)
        const over = s.left < r.right && s.left + 320 > r.left && s.top < r.bottom && s.top + s.height > r.top
        assert.ok(!over, `on top of it: ${where}`)
      }
})

test('a sign-in can only have run out once all of its time has passed', () => {
  const c = new Clock()
  assert.ok(!c.ranOut(1e15), 'with no clock nothing runs out by itself')
  c.took({ left: 100, idle: 1800 }, 1_000_000, true)
  assert.ok(!c.ranOut(1_098_000))
  assert.ok(c.ranOut(1_099_000))
  assert.ok(c.fixed)
  c.took({ left: 1750, idle: 1800 }, 1_000_000, true)
  assert.ok(!c.fixed)
  // Only watching: the idle time goes down by itself, and work still helps.
  c.took({ left: 300, idle: 1800 }, 1_000_000, false)
  assert.ok(!c.fixed)
})

test('opening Style moves the box beside what is being styled', async () => {
  const o = await open()
  o.h1.rect = { left: 10, top: 348, right: 210, bottom: 378, width: 200, height: 30 }
  await o.tap(o.h1)
  const pop = o.$('.pop')
  assert.equal(pop.style.top, '390px')
  pop.scrollHeight = 478
  o.$('details').dispatchEvent(new Ev('toggle', { bubbles: false, composed: false }))
  assert.deepEqual([pop.style.left, pop.style.top], ['222px', '160px'])
})

test('on a phone the box stays in what the keyboard leaves of the screen', async () => {
  const o = await open()
  Object.assign(globalThis, { innerWidth: 390, innerHeight: 664, visualViewport: { height: 330, offsetTop: 20, scale: 1, addEventListener() {} } })
  await o.tap(o.h1)
  const pop = o.$('.pop')
  assert.deepEqual([pop.style.bottom, pop.style.maxHeight], ['314px', '318px'])
  // The keyboard goes, or someone zooms in with two fingers.
  for (const v of [{ height: 664, offsetTop: 0, scale: 1 }, { height: 300, offsetTop: 100, scale: 2 }]) {
    Object.assign((globalThis as any).visualViewport, v)
    win.dispatchEvent(new Ev('resize'))
    assert.deepEqual([pop.style.bottom, pop.style.maxHeight], ['0px', `${664 * 0.62}px`])
  }
})
