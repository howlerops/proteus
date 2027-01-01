// The lists: one real dialog, usable with a keyboard alone, and nothing in it is for good by accident.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { active, at, change, document, Ev, FakeElement, location, open, page, request, Said, win } from './kit.ts'

const two = () => [change({ id: 1, from: 'Todays jobs', to: 'Mine' }), change({ id: 2, from: 'Another line', to: 'Second', route: '/customers' })]
const labels = (o: any, q: string) => o.$('.sheet').querySelectorAll(q).map(o.name)

test('the list is a dialog of its own, and the focus goes in and comes back', async () => {
  const o = await open({ state: { changes: two() } })
  await o.press('Changes')
  const sheet = o.$('.sheet')
  assert.ok(sheet.modal)
  at(o.$('#sheet-h'))
  assert.equal(sheet.getAttribute('aria-labelledby'), 'sheet-h')
  assert.match(sheet.textContent, /Only you see these until you send them/)
  assert.deepEqual(labels(o, 'input'), ['Send: “Todays jobs” is now “Mine”', 'Send: “Another line” is now “Second”'])
  assert.deepEqual(labels(o, '.item .sm'), ['Undo: “Todays jobs” is now “Mine”', 'Undo: “Another line” is now “Second”'])
  assert.match(sheet.textContent, /On this page.*Customers page/)
  const e = await o.key('Escape')
  assert.ok(e.defaultPrevented)
  assert.ok(!sheet.open)
  at(o.button('Changes'))
})

test('the phone’s own way back closes the list and doesn’t leave it half open', async () => {
  const o = await open({ state: { changes: two() } })
  await o.press('Changes')
  const { Ev } = await import('./dom.ts')
  const e = new Ev('cancel', { bubbles: false, composed: false })
  o.$('.sheet').dispatchEvent(e)
  await o.wait(50)
  assert.ok(e.defaultPrevented)
  assert.ok(!o.$('.sheet').open)
})

test('the focus stays on what was pressed, or goes to the next thing', async () => {
  const o = await open({ state: { changes: two() } })
  await o.press('Changes')
  const box = o.$('.sheet input')
  box.focus()
  box.dispatchEvent(new (await import('./dom.ts')).Ev('change', { composed: false }))
  await o.wait(50)
  at(box)
  assert.match(o.$('footer').textContent, /Send 1$/)
  await o.press('Undo: “Todays')
  assert.equal(o.name(active()), 'Send: “Another line” is now “Second”')
  await o.press('Undo: “Another')
  assert.ok(o.$('.sheet').contains(active()), 'still in the list with nothing left in it')
})

test('looking again while a request runs leaves the focus and the page alone', async () => {
  const o = await open({ state: { changes: two(), asks: [request({})] } })
  await o.press('Changes')
  const b = o.button('Undo: “Another')
  b.focus()
  const all = o.$('.sheet').querySelectorAll('*')
  await o.wait(8000)
  assert.ok(o.g.calls.filter((c) => c === 'watch').length > 3)
  at(b)
  assert.ok(all.every((e: any) => e.isConnected), 'nothing was drawn anew')
})

test('nothing ticked: Send is no link, and says why', async () => {
  const o = await open({ state: { changes: two() } })
  await o.press('Changes')
  assert.equal(o.button('Send 2', o.$('footer')).localName, 'a')
  for (const box of o.$('.sheet').querySelectorAll('input')) box.dispatchEvent(new (await import('./dom.ts')).Ev('change', { composed: false }))
  await o.wait(50)
  const send = o.button('Send', o.$('footer'))
  assert.equal(send.localName, 'button')
  assert.equal(o.$('footer').querySelectorAll('a').length, 0)
  await o.press('Send', o.$('footer'))
  assert.equal(o.$('.sheet .err').textContent, 'Tick at least one change first.')
})

test('a row goes to the thing, shows it before and after, and comes back to the list', async () => {
  const o = await open({ state: { changes: [change({ id: 1, from: 'Todays jobs', to: 'Mine' })] } })
  await o.press('Changes')
  await o.press('“Todays jobs” is now', o.$('.sheet'))
  assert.ok(!o.$('.sheet').open)
  assert.ok(o.h1.scrolled > 0)
  assert.equal(o.$('.hover').hidden, false)
  at(o.button('Back to the list'))
  await o.press('Before')
  assert.equal(o.h1.textContent, 'Todays jobs')
  at(o.button('After'))
  await o.press('After')
  assert.equal(o.h1.textContent, 'Mine')
  await o.press('Before')
  await o.press('Back to the list')
  assert.equal(o.h1.textContent, 'Mine', 'the page is as they left it')
  assert.ok(o.$('.sheet').open)
  assert.match(active().textContent, /“Todays jobs” is now “Mine”/)
})

const far = () => [change({ id: 2, from: 'Far away', to: 'Further', route: '/customers' })]
test('a row on another page goes there, in an app that moves by itself', async () => {
  const o = await open({ state: { changes: far() } })
  const there = new FakeElement('h1')
  there.append('Further')
  there.dataset.le = '4.0'
  await o.press('Changes')
  const going = o.press('“Far away”', o.$('.sheet'))
  await o.quiet()
  assert.deepEqual(page.pushed, ['/customers'])
  document.body.replaceChildren(there)
  await going
  assert.equal(page.reloads, 0)
  assert.ok(there.scrolled > 0)
  assert.equal(o.$('.hover').hidden, false)
})

test('and by loading the page where the app doesn’t, which then shows it', async () => {
  const o = await open({ state: { changes: far() } })
  await o.press('Changes')
  await o.press('“Far away”', o.$('.sheet'))
  await o.wait(2000)
  assert.equal(page.reloads, 1)
  assert.equal(location.pathname, '/customers')
  assert.equal((globalThis as any).sessionStorage.getItem('live-edit-show'), '2')
})

test('a page loaded to show a change does that, once', async () => {
  const o = await open({ on: false, state: { changes: [change({ id: 2, from: 'Another line', to: 'Second' })] }, page: () => sessionStorage.setItem('live-edit-show', '2') })
  assert.match(o.$('.toast').textContent, /“Another line” is now “Second”.*Back to the list/)
  assert.ok(o.p.scrolled > 0)
  assert.equal(sessionStorage.getItem('live-edit-show'), null)
})

test('a row whose thing isn’t on the screen says so', async () => {
  const o = await open({ state: { changes: [change({ from: 'In a menu', to: 'In a list' })] } })
  await o.press('Changes')
  await o.press('“In a menu”', o.$('.sheet'))
  assert.match(o.$('.toast').textContent, /isn’t on the screen now/)
})

test('a sent change can be taken back, by its own words', async () => {
  const o = await open({ state: { changes: [change({ id: 5, from: 'Todays jobs', to: 'Mine', sent: 's1' })], sends: [{ id: 's1', at: 1_800_000_000, url: 'https://github.com/o/r/pull/1', count: 1, live: false, items: ['x'] }, { id: 's0', at: 1, url: null, count: 1, live: true }] } })
  await o.press('Changes')
  const text = o.$('.sheet').textContent
  assert.match(text, /Waiting for a developer.*Sent today.*See it on GitHub.*“Todays jobs” is now “Mine”.*Take back/)
  await o.press('Take back: “Todays jobs”')
  assert.equal(o.g.calls.at(-1), 'back')
  assert.equal(o.g.s.changes.length, 0)
  assert.match(o.$('.sheet [role=alert]').textContent, /Taken off your list\. The developer can still see it/)
  assert.ok(o.$('.sheet').contains(active()))
})

test('without the newer gate’s fields the sent list still reads well, with nothing that wouldn’t work', async () => {
  const o = await open({ gate: { back: undefined }, state: { idle: undefined, sends: [{ id: 's1', at: 1_700_000_000, url: null, count: 2, live: false }] } as never })
  await o.press('Changes')
  assert.match(o.$('.sheet').textContent, /Sent November 14.*2 changes/)
  assert.ok(!labels(o, 'button').some((l: string) => l.startsWith('Take back')))
})

test('someone else’s newer words: either one, in a press', async () => {
  const o = await open({ state: { changes: [change({ id: 1, from: 'Todays jobs', to: 'Mine', clash: 'Theirs' })] } })
  await o.press('Changes')
  assert.match(o.$('.sheet').textContent, /This now says “Theirs” on the site/)
  assert.deepEqual(labels(o, '.meta button'), ['Use mine: “Mine”', 'Use theirs: “Theirs”'])
  await o.press('Use mine')
  assert.equal(o.g.s.changes[0]!.clash, null)
})

// ---- requests ----

test('a request that fails is said, and one that is ready too, even after another change', async () => {
  const o = await open({ state: { asks: [request({})] } })
  await o.tap(o.h1)
  await o.type('Mine')
  await o.key('Enter')
  assert.match(o.$('.toast').textContent, /^Changed/)
  Object.assign(o.g.s.asks![0]!, { step: 'failed', note: 'It needs a developer.' })
  await o.wait(1600)
  assert.match(o.$('.toast').textContent, /^That didn’t work: add a chart/)
  assert.match(o.$('.sr').textContent, /^That didn’t work/)
  await o.press('See why')
  assert.match(o.$('.sheet').textContent, /That didn’t work\. It needs a developer\./)
  await o.press('Close')
  o.g.s.asks = [request({ id: 91, text: 'sort them' })]
  await o.back()
  // Ready while something is being typed.
  await o.tap(o.h1)
  await o.type('More')
  o.g.s.asks[0]!.step = 'ready'
  await o.wait(1600)
  assert.match(o.$('.sr').textContent, /^Ready to look at: sort them/)
  assert.equal(o.fields()[0].value, 'More')
  at(o.fields()[0])
  assert.equal(o.$('.count').textContent, '2', 'it is counted')
})

test('what a request is removed with is a word, and it can be put back', async () => {
  const o = await open({ state: { asks: [request({ step: 'ready', note: 'Done.' })] } })
  await o.press('Changes')
  const ready = o.$('.item .meta').querySelectorAll('a, button')
  assert.deepEqual(ready.map((b: any) => b.textContent), ['Try it', 'Add to my changes', 'Remove'])
  await o.press('Remove')
  at(o.button('Put it back'))
  assert.ok(!o.g.calls.includes('drop'))
  await o.press('Put it back')
  await o.wait(20_000)
  assert.ok(!o.g.calls.includes('drop'))
  await o.press('Remove')
  await o.wait(9000)
  assert.equal(o.g.calls.filter((c) => c === 'drop').length, 1)
  assert.ok(o.$('.sheet').contains(active()))
  assert.doesNotMatch(o.$('.sheet').textContent, /add a chart/)
})

test('a browser that can’t show the result says so before anyone asks', async () => {
  const o = await open()
  await o.press('Ask')
  assert.doesNotMatch(o.$('.pop').textContent, /Chrome or Edge/)
  await o.press('Close')
  const was = navigator.userAgent
  ;(navigator as any).userAgent = 'Mozilla/5.0 (Macintosh) Version/26.0 Safari/605.1.15'
  await o.press('Ask')
  assert.match(o.$('.pop').textContent, /have to look at the result before you can add it, and this browser can’t show it/)
  await o.press('Close')
  // One that's ready is never offered there, unless they looked at it somewhere else.
  o.g.s.asks = [request({ step: 'ready', text: 'sort them' })]
  await o.back()
  await o.press('Changes')
  const offers = () => o.$('.item .meta').querySelectorAll('a, button').map((b: any) => b.textContent)
  assert.deepEqual(offers(), ['Remove'])
  assert.match(o.$('.item').textContent, /this browser can’t show it\. Open the editor in Chrome or Edge, on a computer or an Android phone\./)
  o.g.s.asks[0]!.seen = true
  await o.back()
  assert.deepEqual(offers(), ['Add to my changes', 'Nearly, but…', 'Remove'])
  ;(navigator as any).userAgent = was
})

test('a result is looked at before it’s added, and the next step stands out', async () => {
  const o = await open({ state: { asks: [request({ step: 'ready', note: 'Done.' })] }, gate: { accept: async () => { throw new Said('Look at it first.') } } })
  await o.press('Changes')
  const main = () => o.$('.item .meta').querySelectorAll('.primary').filter((b: any) => !b.className.includes('dim')).map((b: any) => b.textContent)
  assert.deepEqual(main(), ['Try it'])
  assert.match(o.$('.item').textContent, /Try it first\. Then you can add it\./)
  await o.press('Add to my changes')
  assert.equal(o.$('.sheet [role=alert]').textContent, 'Look at it first.')
  o.g.s.asks![0]!.seen = true
  win.dispatchEvent(new Ev('focus'))
  await o.wait()
  assert.deepEqual(main(), ['Add to my changes'])
  assert.doesNotMatch(o.$('.item').textContent, /Try it first/)
})

test('a reply says what it’s about, goes with the result it’s about, and shows what was said', async () => {
  const o = await open({ state: { asks: [request({ step: 'ready', seen: true })] } })
  await o.press('Changes')
  await o.press('Nearly, but…')
  assert.ok(!o.$('.sheet').open)
  assert.match(o.$('.pop').textContent, /^Nearly, but….*goes on from its last result for “add a chart”/)
  at(o.fields()[0])
  await o.press('Ask', o.$('.pop'))
  assert.match(o.$('.pop .err').textContent, /Say what should be different/)
  await o.type('make it smaller')
  await o.key('Escape')
  assert.ok(o.has('.pop'), 'words that aren’t sent aren’t lost')
  await o.press('Ask', o.$('.pop'))
  assert.ok(o.g.calls.includes('ask after 90'))
  Object.assign(o.g.s.asks![1]!, { text: 'add a chart', replies: ['make it smaller'] })
  await o.back()
  await o.press('Changes')
  assert.match(o.$('.sheet').textContent, /add a chartThen: make it smallerWorking on it\. You keep the last result until then/)
  // The next thing asked for is no reply.
  await o.press('Close')
  await o.press('Ask')
  assert.match(o.$('.pop').textContent, /^Change this page/)
})

// ---- links ----

const leads = (link: any, to: string) => {
  link.setAttribute('href', to)
  const [pathname, search = ''] = to.split('?')
  Object.assign(link, { origin: 'http://app', pathname, search: search && `?${search}`, href: `http://app${to}` })
}
test('a link can be followed from its box, by the app itself, and editing goes on', async () => {
  const o = await open()
  const heard: string[] = []
  o.link.addEventListener('click', (e: any) => (e.preventDefault(), heard.push('app'), (location.pathname = '/reports')))
  leads(o.link, '/reports')
  await o.tap(o.link)
  assert.deepEqual(heard, [], 'a tap alone never follows it')
  // Words that aren't kept yet are never lost by leaving.
  await o.type('All reports')
  await o.press('Go to this page')
  assert.deepEqual(heard, [])
  assert.match(o.$('.pop').textContent, /You haven’t pressed Change yet/)
  await o.press('Don’t keep them')
  await o.tap(o.link)
  await o.press('Go to this page')
  assert.deepEqual(heard, ['app'])
  assert.ok(!o.has('.pop'))
  assert.ok(o.button('Done'), 'still editing')
  await o.tap(o.link)
  assert.deepEqual(heard, ['app'], 'and taps are ours again')
  assert.throws(() => o.button('Go to this page'), 'not from the page it leads to')
  await o.wait(11_000)
  assert.equal(sessionStorage.getItem('live-edit-on'), null)
})

test('a link that the page points elsewhere under an open box isn’t followed', async () => {
  const o = await open()
  let heard = 0
  o.link.addEventListener('click', () => heard++)
  leads(o.link, '/reports')
  await o.tap(o.link)
  leads(o.link, '/leave')
  await o.press('Go to this page')
  assert.equal(heard, 0)
  await o.press('Go to this page')
  assert.equal(heard, 1, 'though it is when pressed again')
})

test('a page that loads from scratch starts with editing on, once', async () => {
  const o = await open({ on: false, page: () => sessionStorage.setItem('live-edit-on', '1') })
  assert.ok(o.button('Done'))
  assert.equal(sessionStorage.getItem('live-edit-on'), null)
})

test('only a link to another page of this site is one to go to', async () => {
  const o = await open()
  for (const [to, more] of [['/', {}], ['/#top', { pathname: '/' }], ['/__live/api', {}], ['/x', { origin: 'https://other.example' }], ['javascript:go()', { origin: 'null', pathname: 'go()' }]] as const) {
    leads(o.link, to)
    Object.assign(o.link, more)
    await o.tap(o.link)
    assert.throws(() => o.button('Go to this page'), to)
    await o.press('Close')
  }
  leads(o.link, '/x')
  o.link.setAttribute('download', '')
  await o.tap(o.link)
  assert.throws(() => o.button('Go to this page'))
})

// ---- without a pointer ----

test('every text on the page is in a list, and each opens its box', async () => {
  const o = await open({ page() {
    const script = new FakeElement('script')
    script.append('not words')
    script.dataset.le = '9.9'
    document.body.append(script)
  } })
  await o.press('Words on this page')
  assert.deepEqual(o.$('.sheet').querySelectorAll('.go').map((b: any) => b.textContent), ['Todays jobsPage title', 'Another lineText', 'ReportsLink', 'Ines OkaforTable cell'])
  const b = o.$('.sheet').querySelectorAll('.go')[1]
  b.focus()
  assert.equal(o.$('.hover').hidden, false, 'outlined on the page as the focus reaches it')
  b.click()
  await o.wait()
  assert.ok(!o.$('.sheet').open)
  assert.equal(o.fields()[0].value, 'Another line')
  at(o.fields()[0])
  await o.type('Second')
  await o.key('Enter')
  assert.equal(o.p.textContent, 'Second')
  at(o.button('Words on this page'), 'back to where the next one can be chosen')
})

test('what has the keyboard’s focus on the page is outlined, and gets it back', async () => {
  const o = await open()
  o.link.focus()
  assert.equal(o.$('.hover').hidden, false)
  await o.key('Enter')
  at(o.fields()[0])
  await o.key('Escape')
  at(o.link)
  await o.key('Enter')
  await o.type('All reports')
  await o.key('Enter')
  at(o.link)
})

test('Escape closes what is ours, and is the app’s when nothing of ours is open', async () => {
  const o = await open()
  const heard: string[] = []
  document.addEventListener('keydown', (e: any) => heard.push(e.key))
  await o.tap(o.link)
  await o.key('Escape')
  assert.deepEqual(heard, [])
  assert.ok(!o.has('.pop'))
  const e = await o.key('Escape')
  assert.deepEqual(heard, ['Escape'])
  assert.ok(!e.defaultPrevented)
  assert.ok(o.button('Done'), 'still editing')
})

test('on a phone the box starts at its heading, so no keyboard comes up', async () => {
  const o = await open()
  Object.assign(globalThis, { innerWidth: 390 })
  await o.tap(o.h1)
  at(o.$('#box-h'))
})

test('the counter isn’t there for nothing', async () => {
  const o = await open()
  assert.ok(!o.has('.count'))
  assert.equal(o.button('Changes').textContent.trim(), 'Changes')
})
