// The app's own dialogs: one that keeps the focus in, and one that switches off the rest of the page.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { active, at, document, Ev, FakeElement, open } from './kit.ts'

test('a dialog of the app’s that keeps the focus in doesn’t take it from the toolbar', async () => {
  const o = await open({ on: false })
  // As Radix and others write it.
  const inside = (e: any) => e === o.link
  let last: any = o.link
  let heard = 0
  document.addEventListener('focusin', (e: any) => (heard++, inside(e.target) ? (last = e.target) : last.focus()))
  document.addEventListener('focusout', (e: any) => (heard++, e.relatedTarget && !inside(e.relatedTarget) && last.focus()))
  // And one that listens before the page does.
  document.addEventListener('click', (e: any) => !inside(e.target) && (e.preventDefault(), e.stopImmediatePropagation()), true)
  o.link.focus()
  const before = heard
  await o.press('Edit page')
  at(o.button('Changes'))
  await o.tap(o.h1)
  at(o.fields()[0])
  await o.type('Mine')
  await o.press('Change', o.$('.pop'))
  assert.equal(o.h1.textContent, 'Mine')
  assert.equal(heard, before, 'the app heard nothing of it')
})

test('a native dialog in the app takes the toolbar along, and gives it back', async () => {
  const o = await open()
  const d = new FakeElement('dialog')
  const inner = new FakeElement('h2')
  inner.append('Sure?')
  inner.dataset.le = '5.0'
  d.append(inner)
  document.body.append(d)
  d.showModal()
  await o.wait(50)
  assert.ok(!o.button('Changes').inert, 'it can be pressed')
  await o.tap(inner)
  assert.equal(o.fields()[0].value, 'Sure?')
  at(o.fields()[0])
  await o.key('Escape')
  await o.press('Changes')
  assert.ok(o.$('.sheet').open)
  await o.key('Escape')
  d.close()
  await o.wait(50)
  assert.equal(o.host().parentNode, document.documentElement)

  // Taken off the page with the toolbar in it, as React does.
  d.showModal()
  await o.wait(50)
  assert.equal(o.host().parentNode, d)
  await o.tap(inner)
  await o.type('Are you sure?')
  d.remove()
  await o.wait(50)
  assert.equal(o.host().parentNode, document.documentElement)
  assert.equal(o.fields()[0].value, 'Are you sure?', 'with what was typed')
  at(o.fields()[0])
})

test('a dialog that opens over the list doesn’t shut it in', async () => {
  const o = await open()
  await o.press('Changes')
  const d = new FakeElement('dialog')
  document.body.append(d)
  d.showModal()
  await o.wait(50)
  assert.ok(!o.button('Close').inert)
  await o.key('Escape')
  assert.ok(!o.$('.sheet').open)
})

test('keys and presses in the toolbar stay in the toolbar', async () => {
  const o = await open()
  const heard: string[] = []
  for (const t of ['click', 'pointerdown', 'keydown', 'input', 'paste', 'focusin']) document.addEventListener(t, (e: any) => heard.push(e.type), true)
  await o.press('Ask')
  await o.type('x')
  await o.key('k')
  active().dispatchEvent(new Ev('paste'))
  assert.deepEqual(heard, [])
})
