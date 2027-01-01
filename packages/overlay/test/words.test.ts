// Typed words are never lost, and nobody is left guessing why nothing happened.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { at, open } from './kit.ts'

test('words stay in their box when the change fails, and the message belongs to the field', async () => {
  const o = await open()
  await o.tap(o.h1)
  await o.type('A long sentence I typed')
  o.g.offline = true
  await o.key('Enter')
  const field = o.fields()[0]
  assert.equal(field.value, 'A long sentence I typed')
  at(field)
  const err = o.$('.err')
  assert.match(err.textContent, /offline/)
  assert.equal(err.getAttribute('role'), 'alert')
  assert.equal(field.getAttribute('aria-describedby'), err.getAttribute('id'))
  assert.equal(field.getAttribute('aria-invalid'), 'true')

  // And they can be sent once the network is back.
  o.g.offline = false
  await o.key('Enter')
  assert.equal(o.h1.textContent, 'A long sentence I typed')
  assert.ok(!o.has('.pop'))
  assert.match(o.$('.toast').textContent, /^Changed\. Only you can see it until you send it\./)
  assert.match(o.$('.sr').textContent, /^Changed\./)
})

test('words stay when a style is picked', async () => {
  const o = await open()
  o.h1.computed = { 'font-size': '30px' }
  o.g.style = { 'font-size': '18px' }
  await o.tap(o.h1)
  await o.type('Half a sentence')
  await o.press('Large')
  assert.equal(o.fields()[0].value, 'Half a sentence')
  at(o.button('Large'))
  assert.equal(o.g.s.changes.length, 1)
})

for (const [how, leave] of [
  ['a tap on another text', (o: any) => o.tap(o.p)],
  ['a tap on nothing', (o: any) => o.tap(o.h1.parentNode)],
  ['the cross', (o: any) => o.press('Close')],
  ['Escape', (o: any) => o.key('Escape')],
  ['Changes', (o: any) => o.press('Changes')],
  ['Done', (o: any) => o.press('Done')],
  ['the way to ask for more', (o: any) => o.press('Want something bigger')],
] as const) {
  test(`${how} doesn’t throw typed words away`, async () => {
    const o = await open()
    await o.tap(o.h1)
    await o.type('Half a sentence')
    await leave(o)
    assert.equal(o.fields()[0]?.value, 'Half a sentence')
    assert.match(o.$('.err').textContent, /haven’t pressed Change yet/)
    at(o.fields()[0])
    await o.press('Don’t keep them')
    assert.ok(!o.has('.pop'))
    assert.equal(o.h1.textContent, 'Todays jobs')
    assert.deepEqual(o.g.calls.filter((c) => c === 'change'), [])
  })
}

test('a request that isn’t sent yet is kept the same way', async () => {
  const o = await open()
  await o.press('Ask')
  await o.type('show them by date')
  await o.key('Escape')
  assert.equal(o.fields()[0].value, 'show them by date')
  assert.match(o.$('.err').textContent, /haven’t pressed Ask yet/)
  o.g.offline = true
  await o.press('Ask', o.$('.pop'))
  assert.equal(o.fields()[0].value, 'show them by date')
  at(o.fields()[0])
})

test('Change says why nothing happens with no words, or the same ones', async () => {
  const o = await open()
  await o.tap(o.h1)
  await o.press('Change', o.$('.pop'))
  assert.match(o.$('.err').textContent, /the words it has now/)
  at(o.fields()[0])
  await o.type('   ')
  assert.ok(!o.has('.err'), 'the message goes once they type')
  await o.press('Change', o.$('.pop'))
  assert.match(o.$('.err').textContent, /no words here yet/)
  assert.deepEqual(o.g.calls.filter((c) => c === 'change'), [])
})

test('of two texts, the one that failed keeps its words and the other is done', async () => {
  const o = await open()
  o.link.setAttribute('aria-label', 'Go to reports')
  await o.tap(o.link)
  assert.deepEqual(o.fields().map((f: any) => f.getAttribute('aria-label')), ['Words on the page', 'Read aloud, not shown'])
  assert.match(o.$('.pop').textContent, /hear “Go to reports” here/)
  await o.type('All reports', 0)
  await o.type('Go to all reports', 1)
  // The page takes the first, and the second never shows.
  await o.key('Enter')
  assert.equal(o.link.textContent, 'All reports')
  assert.deepEqual(o.fields().map((f: any) => f.value), ['All reports', 'Go to all reports'])
  assert.match(o.$('.err').textContent, /didn’t work here, so nothing changed/)
  at(o.fields()[1])
  assert.equal(o.g.s.changes.length, 1)
})

test('Enter while picking a suggestion doesn’t send half a word', async () => {
  const o = await open()
  await o.tap(o.h1)
  await o.type('きょう')
  await o.key('Enter', { isComposing: true })
  await o.key('Escape', { isComposing: true })
  assert.ok(!o.has('.err'))
  assert.deepEqual(o.g.calls.filter((c) => c === 'change'), [])
  await o.key('Enter')
  assert.equal(o.h1.textContent, 'きょう')
})

test('a style that makes no difference is taken back, and said', async () => {
  const o = await open()
  o.h1.computed = { 'font-size': '30px', color: 'black' }
  o.g.style = {}
  await o.tap(o.h1)
  await o.press('Large')
  assert.match(o.$('.err').textContent, /makes no difference here, so nothing changed/)
  assert.equal(o.g.s.changes.length, 0)
  assert.deepEqual(o.g.calls.slice(-2), ['change', 'undo'])
})

test('a style’s name for the list comes from the code, never from a record', async () => {
  const o = await open({ texts: (text) => (text === 'Ines Okafor' ? { state: 'data' } : {}) })
  for (const e of [o.h1, o.td]) {
    o.h1.classList.toggle('text-lg', false)
    o.h1.computed = { 'font-size': '30px' }
    o.g.style = { 'font-size': '18px' }
    await o.tap(e)
    await o.press('Large')
    if (o.has('.pop')) await o.press('Close')
  }
  assert.deepEqual(o.g.labels, ['Todays jobs', 'Table cell'])
})

for (const [state, says] of [['data', /comes from your records, so it changes there/], ['code', /in the code, but not where I can change it/], ['unsure', /More than one place/]] as const) {
  test(`says plainly why it can’t be changed: ${state}`, async () => {
    const o = await open({ texts: () => ({ state }) as never })
    await o.tap(o.td)
    assert.equal(o.fields().length, 0)
    const why = o.$('#why')
    assert.match(why.textContent, says)
    if (state !== 'data') assert.doesNotMatch(why.textContent, /records/)
    // The box is named by its heading and described by what it says.
    assert.equal(o.$('.pop').getAttribute('aria-labelledby'), 'box-h')
    assert.equal(o.$('.pop').getAttribute('aria-describedby'), 'why')
    assert.equal(o.$('#box-h').textContent, 'Table cell')
    at(o.$('#box-h'))
  })
}

test('words that are there to see and to hear are told apart from a real doubt', async () => {
  const o = await open({ texts: () => ({ state: 'unsure' }) })
  o.link.setAttribute('aria-label', 'Reports')
  await o.tap(o.link)
  assert.match(o.$('#why').textContent, /once to see and once to be read aloud/)
})
