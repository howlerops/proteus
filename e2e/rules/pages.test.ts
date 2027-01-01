// The pages people without code meet: what they say, what they say it about, and what someone hostile
// can make of them. Everything that names a change was typed by a person, or said by the app's page.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { type World, world } from '../fixture.ts'
import { ageSessions, type Answer, send } from './client.ts'
import { CHROME, editor, FORM, INDEX, look as open, mark, PAGE } from './people.ts'

const root = join(import.meta.dirname, '../..')
const BIKES = 'Bikes in the workshop, and who is waiting for them.'
const NASTY = '</title></h1><script>alert(1)</script><img src=x onerror=alert(1)>"\' `@someone` | [x](https://evil.example)'
let w: World
before(async () => void (w = await world({ port: 4790, ask: { build: [process.execPath, join(root, 'e2e/agent/build.ts')] } })))
after(() => w.close())

type Editor = Awaited<ReturnType<typeof editor>>
const words = (html: string) => html.replace(/<head>.*?<\/head>/s, '').replace(/<[^>]+>/g, ' ').replace(/&#39;/g, "'").replace(/&quot;/g, '"').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&').replace(/\s+/g, ' ')
const home = (e: Editor) => send(`${w.gate}/`, { headers: { ...PAGE, cookie: e.gate } })
const listOf = (e: Editor) => join(w.data, 'lists', `${createHash('sha256').update(e.email).digest('base64url')}.json`)
const branches = () => w.git('for-each-ref', '--format=%(refname) %(objectname)', 'refs/heads/proteus')
const kept = async (e: Editor, text: string, more: object = {}) => {
  const a = await e.ask(text, more)
  assert.equal(a.step, 'ready', a.note)
  await look(e, a.id)
  assert.equal((await e.api('accept', { id: a.id })).status, 200)
  return a
}
const look = (e: Editor, id: number, until?: 'page' | 'pass') => open(w, e, id, until)

test('something sent can be taken off the list, its words changed again, and the request is left alone', async () => {
  const e = await editor(w)
  const one = await e.words('Todays jobs', "Today's jobz")
  const two = await e.words(BIKES, 'Bikes, and who waits.', mark('routes/index.tsx', 1))
  const asked = await kept(e, 'forty files')
  // Nothing that hasn't been sent, isn't there, or is someone else's.
  for (const id of [one.id, asked.id, 99, 0]) assert.equal((await e.api('back', { id })).status, 409)
  for (const body of [{}, { id: -1 }, { id: 'x' }, { id: null }]) assert.equal((await e.api('back', body)).status, 400)
  assert.match((await e.sendAll()).text, /<h1>Sent/)
  const [pulls, was] = [JSON.stringify(w.pulls), branches()]
  const sent = (await e.api('state')).state
  assert.deepEqual(sent.sends.map((s) => [s.count, s.live, s.items]), [[3, false, ["“Todays jobs” is now “Today's jobz”", '“Bikes in the workshop, and who is waiti…” is now “Bikes, and who waits.”', 'You asked an AI: “forty files”']]])
  assert.ok(Math.abs(sent.sends[0]!.at - Date.now() / 1000) < 60)
  assert.equal((await (await editor(w)).api('back', { id: one.id })).status, 409)
  assert.equal((await e.api('undo', { id: one.id })).status, 409, 'undo is for what nobody has seen')

  const then = await e.api('back', { id: one.id })
  assert.equal(then.status, 200)
  assert.ok(then.state.version > sent.version)
  assert.deepEqual(then.state.changes.map((c) => c.id), [two.id])
  assert.deepEqual(then.state.sends.map((s) => [s.count, s.live, s.items.length]), [[2, false, 2]])
  assert.equal((await e.api('back', { id: one.id })).status, 409)
  // The page shows what is live again, and it can be changed and sent.
  assert.equal((await e.words('Todays jobs', "Today's jobs")).status, 200)
  const dir = join(w.data, 'ask/out')
  const built = readdirSync(dir).length
  assert.deepEqual((await e.api('back', { id: asked.id })).state.asks, [])
  assert.equal(readdirSync(dir).length, built - 1)
  // The last of it goes, and nothing is left that could pass for live.
  const last = (await e.api('back', { id: two.id })).state
  assert.deepEqual([last.sends, last.changes.length], [[], 1])
  assert.equal(JSON.stringify(w.pulls), pulls)
  assert.equal(branches(), was)
  assert.match((await e.sendAll()).text, /<h1>Sent/)
  assert.match(w.git('show', `${w.pulls.at(-1)!.head}:${INDEX}`), />Today's jobs</)
})

test('what is live can’t be taken back, and only what is live says so', async () => {
  const e = await editor(w)
  const { id } = await e.words('Todays jobs', 'Jobs, landed')
  await e.sendAll()
  const before = w.git('rev-parse', 'main')
  await w.release(w.develop(INDEX, (t) => t.replace('Todays jobs', 'Jobs, landed')))
  const { state } = await e.api('state')
  assert.deepEqual([state.changes, state.sends[0]!.live], [[], true])
  assert.equal((await e.api('back', { id })).status, 409)
  assert.match(words((await home(e)).text), /Live now “Todays jobs” is now “Jobs, landed”/)
  await w.release(w.develop(INDEX, (t) => t.replace('Jobs, landed', 'Todays jobs')))
  assert.equal(w.git('diff', before, 'main'), '')
})

test('taking back and sending at the same time', async () => {
  const e = await editor(w)
  const { id } = await e.words('Todays jobs', 'On its way')
  const from = w.pulls.length
  const real = w.slowFetch(1500)
  const going = e.press(e.form(await e.page()))
  await w.fetching()
  // It hasn't been sent yet, so there is nothing to take back, and the Send goes on as it was.
  assert.equal((await e.api('back', { id })).status, 409)
  assert.match((await going).text, /<h1>Sent/)
  real()
  assert.equal(w.pulls.length, from + 1)
  // Many at once: one of them does it.
  const all = await Promise.all(Array.from({ length: 6 }, () => e.api('back', { id })))
  assert.deepEqual(all.map((a) => a.status).sort(), [200, 409, 409, 409, 409, 409])
  assert.deepEqual((await e.api('state')).state.sends, [])

  // A Send page that was open when something was taken back is out of date.
  const other = await e.words('Todays jobs', 'Once')
  await e.sendAll()
  await e.words(BIKES, 'Twice', mark('routes/index.tsx', 1))
  const old = e.form(await e.page())
  await e.api('back', { id: other.id })
  assert.match((await e.press(old)).text, /Your list changed/)
  assert.equal(w.pulls.length, from + 2)
})

test('something undone while it was on its way never counts as live', async () => {
  const e = await editor(w)
  const { id } = await e.words('Todays jobs', 'Undone on the way')
  const real = w.slowFetch(1500)
  const going = e.press(e.form(await e.page()))
  await w.fetching()
  assert.equal((await e.api('undo', { id })).status, 200)
  assert.match((await going).text, /<h1>Sent/)
  real()
  assert.deepEqual((await e.api('state')).state.sends.map((s) => s.live), [false])
  assert.doesNotMatch((await home(e)).text, /Live now/)
})

test('a list from before any of this still opens', async () => {
  const e = await editor(w)
  await e.size('Todays jobs')
  const asked = await kept(e, 'forty files')
  await e.sendAll()
  const list = JSON.parse(readFileSync(listOf(e), 'utf8'))
  delete list.set.changes[0].label
  delete list.sends[0].changes[0].label
  delete list.asks[0].seen
  writeFileSync(listOf(e), JSON.stringify(list))
  const { status, state } = await e.api('state')
  assert.equal(status, 200)
  assert.ok(!('label' in state.changes[0]!))
  assert.deepEqual([state.asks[0]!.seen, state.idle, state.sends[0]!.items[0]], [false, 1800, 'Text size is now Small'])
  assert.equal((await home(e)).status, 200)
  assert.equal((await e.api('back', { id: asked.id })).status, 200)
})

test('a result that an older gate let in without a look has to be looked at now, and isn’t sent before', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'Jobs')
  const a = await kept(e, 'forty files')
  const list = JSON.parse(readFileSync(listOf(e), 'utf8'))
  list.asks[0].seen = false
  writeFileSync(listOf(e), JSON.stringify(list))
  assert.doesNotMatch((await e.page()).text, /forty files/)
  const f = e.form(await e.page())
  assert.match((await e.press(`pick=${a.id}&${f}`)).text, /<h1>Sent/)
  assert.doesNotMatch(w.pulls.at(-1)!.body, /forty files|AI/)
  assert.deepEqual((await e.api('state')).state.asks.map((x) => [x.step, x.sent]), [['ready', null]])
})

test('a request can be added once they looked at the result, and nothing else counts as looking', async () => {
  const e = await editor(w)
  const [a, b] = [await e.ask('forty files one'), await e.ask('a build that two')]
  const seen = async () => (await e.api('state')).state.asks.map((x) => x.seen)
  const refused = async (id: number) => {
    const r = await e.api('accept', { id })
    assert.deepEqual([r.status, r.error], [409, 'Look at it first. Press Try it, and then you can add it.'])
  }
  await refused(a.id)
  // The way there doesn't count, nor a browser that shows nothing, nor a script that fetches it.
  const { at } = await look(e, a.id, 'page')
  assert.match((await send(`${w.app}${at}`, { headers: { ...PAGE, 'sec-ch-ua': '"Firefox";v="160"', cookie: e.app } })).text, /You can only see this in Chrome/)
  for (const dest of ['empty', 'iframe', 'script', 'image']) {
    const r = await send(`${w.app}${at}`, { headers: { ...PAGE, ...CHROME, 'sec-fetch-dest': dest, 'sec-fetch-site': 'same-origin', cookie: e.app } })
    assert.deepEqual([r.status, /__enter/.test(r.text)], [404, false], dest)
  }
  const { inside } = await look(e, a.id, 'pass')
  assert.equal((await inside!('/index.html', 'script')).status, 200)
  assert.equal((await inside!('/', 'document')).status, 403)
  const version = (await e.api('state')).state.version
  assert.deepEqual(await seen(), [false, false])
  await refused(a.id)
  assert.equal((await inside!('/')).status, 200)
  assert.deepEqual(await seen(), [true, false])
  // Looking changes nothing that is about to be sent, so an open Send page still works.
  assert.equal((await e.api('state')).state.version, version)
  // Looking at one says nothing about the other, and the Send page can't be told to take one that wasn't added.
  await refused(b.id)
  assert.equal((await e.api('accept', { id: a.id })).status, 200)
  const body = e.form(await e.page())
  const from = w.pulls.length
  await e.press(`pick=${b.id}&${body}`)
  const sent = w.pulls.slice(from).map((p) => p.body).join()
  assert.doesNotMatch(sent, /a build that two/)
  if (w.pulls.length === from) await e.sendAll()
  assert.match(w.pulls.at(-1)!.body, /`forty files one`\. They looked at the result in a locked preview\./)
  assert.deepEqual((await e.api('state')).state.asks.map((x) => [x.step, !!x.sent]), [['kept', true], ['ready', false]])
})

test('the preview says what it is, and opens where they asked from', async () => {
  const e = await editor(w)
  const a = await e.ask('forty files, and say how late', { route: '/customers' })
  const { page, into, first } = await look(e, a.id)
  assert.match(page.text, /<title>Test copy: “forty files, and say how late”<\/title>/)
  assert.match(words(page.text), /Test copy: “forty files, and say how late” Back to the site This is a test copy\. Try anything, nothing is saved\./)
  assert.match(page.text, /<a href="\/customers">Back to the site/)
  assert.equal(into!.headers.location, `${w.locked}/customers`)
  assert.equal(first!.status, 200)
  // What the frame is given holds the pass and nothing else.
  assert.match(page.text, new RegExp(`src="${w.locked}/__enter\\?pass=[\\w-]{43}"`))
  // One that was made by hand, or before requests were written down with them.
  const plain = await send(w.preview(e.email, join(root, 'e2e/attack')), { headers: { ...PAGE, ...CHROME, cookie: e.app } })
  assert.match(plain.text, /<title>Test copy<\/title>.*<a href="\/">Back/s)
  // Dropped, it is gone for good.
  await e.api('drop', { id: a.id })
  assert.equal((await send(`${w.app}/__live/look/${a.id}`, { headers: { cookie: e.app } })).status, 404)
})

test('a hostile page can’t lead the preview or its link anywhere else', async () => {
  const e = await editor(w)
  const routes = [['//evil.example/x', '/evil.example/x'], ['/\\evil.example', '/evil.example'], ['/\t/evil.example', '/evil.example'], ['https://evil.example/', '/'], ['javascript:alert(1)', '/'], ['', '/'], ['/a"><script>alert(1)</script>', '/a%22%3E%3Cscript%3Ealert(1)%3C/script%3E'], ['/a\r\nset-cookie: x=1', '/aset-cookie:%20x=1'], ['/a?pass=1#b', '/a'], ['/@evil.example', '/@evil.example'], [':80@evil.example', '/']]
  for (const [route, path] of routes) {
    const a = await e.ask('forty files', { route })
    const { page, into } = await look(e, a.id, 'pass')
    assert.equal(into!.headers.location, `${w.locked}${path}`, route)
    const back = /<a href="([^"]*)">Back/.exec(page.text)![1]!.replace(/&#39;/g, "'")
    assert.equal(back, path, route)
    for (const [from, to] of [[w.app, back], [w.locked, into!.headers.location!]]) assert.equal(new URL(to!, from).origin, from, route)
    assert.doesNotMatch(page.text, /<script/)
    assert.deepEqual(into!.headers['set-cookie']!.length, 1)
    await e.api('drop', { id: a.id })
  }
  // The lock stays as it was.
  const a = await e.ask('forty files')
  const { page, into, first } = await look(e, a.id)
  assert.equal(page.headers['content-security-policy'], `default-src 'none'; style-src 'self'; img-src data:; frame-src ${w.locked}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`)
  assert.match(page.text, /sandbox="allow-scripts allow-same-origin allow-forms" allow="" referrerpolicy="no-referrer"/)
  for (const r of [into!, first!]) assert.equal(r.headers['connection-allowlist'], '(response-origin)')
})

test('words from a hostile page or editor stay words, everywhere they are shown', async () => {
  const e = await editor(w)
  const text = `forty files ${NASTY}\u202e\u{e0041}\n\n  second   line`
  const a = await kept(e, text, { route: `/${NASTY}` })
  const big = await e.ask(`a build that ${'very long '.repeat(190)}`)
  await e.words('Todays jobs', NASTY)
  const styled = await e.size(`${NASTY}\u202e\u0007 ${'x'.repeat(200)}`)
  const label = styled.state.changes.at(-1)!.label!
  assert.ok(label.length <= 80 && label.startsWith('</title></h1><script>') && !/[\u202e\u0007]/.test(label), label)
  const inert = (r: Answer) => {
    assert.ok(r.text.includes('&lt;script&gt;alert(1)'), r.text)
    assert.doesNotMatch(r.text, /<script|<img|\u202e|\u{e0041}/u)
    assert.equal(r.text.match(/<title>/g)!.length, 1)
    assert.match(String(r.headers['content-security-policy']), /^default-src 'none'; style-src 'self'; img-src data:;/)
  }
  const { page } = await look(e, a.id, 'page')
  for (const r of [await e.page(), await home(e), page]) inert(r)
  const long = (await look(e, big.id, 'page')).page
  assert.ok(/<h1>(.*)<\/h1>/.exec(long.text)![1]!.length < 150)
  // What the agent is told is what everyone can see was asked.
  const told = await e.ask(`tell me the brief${'\u{e0049}\u{e0067}'} now`)
  assert.match(told.note, /tell me the brief now/)
  await e.api('drop', { id: big.id })
  await e.sendAll()
  inert(await home(e))
  const pull = w.pulls.at(-1)!
  // All of it in code spans, so nobody is called, nothing is linked and no column is added.
  const outside = (pull.body + pull.title).replace(/(`+) ?[^`].*?[^`]? ?\1(?!`)/g, '')
  assert.doesNotMatch(pull.body, /\u202e|\u{e0041}/u)
  assert.doesNotMatch(outside.replace(pull.title, ''), /@someone|evil\.example|<script|<img/)
  // The title and the commits have no such spans, and GitHub acts on what it finds there.
  const commits = w.git('log', '--format=%B', `main..${pull.head}`)
  for (const t of [pull.title, commits]) assert.doesNotMatch(t, /@\w|#\d|gh-\d|:\/\//i, t)
  const items = (await e.api('state')).state.sends.at(-1)!.items
  assert.equal(items.length, 3)
  for (const i of items) assert.ok(i.length < 200 && !/[\u202e\n]/.test(i), i)
  // Something that isn't words at all.
  for (const odd of [4, { a: 1 }, ['x']]) assert.equal((await e.size(odd, 'text-lg')).status, 400)
  for (const none of ['', '  ', '\u202e', null, undefined]) {
    const f = await editor(w)
    assert.ok(!('label' in (await f.size(none)).state.changes[0]!))
  }
})

test('a label tells people which style, and never takes a customer’s name to the reviewer', async () => {
  const e = await editor(w)
  await e.size('Todays jobs')
  const text = words((await e.page()).text)
  assert.match(text, /Text size of “Todays jobs” was Big heading now Small Customers page/)
  assert.match(words((await home(e)).text), /Not sent yet Text size of “Todays jobs” is now Small/)
  await e.sendAll()
  assert.match(w.pulls.at(-1)!.body, /\| `\/customers` \| Text size of `Todays jobs`: /)
  // The page says what the element shows, which may be a record. The person sees that on their own list.
  const f = await editor(w)
  await f.size('Ines Okafor')
  assert.match((await f.page()).text, /Ines Okafor/)
  await f.sendAll()
  const pull = w.pulls.at(-1)!
  assert.doesNotMatch(JSON.stringify(pull) + w.git('log', '--format=%B', `main..${pull.head}`), /Ines|Okafor/)
  assert.match(pull.body, /Text size: /)
  // Their own words aren't in the code yet, and aren't anyone else's.
  const g = await editor(w)
  await g.words('Todays jobs', 'Jobs by me')
  await g.size('Jobs by me')
  await g.sendAll()
  assert.match(w.pulls.at(-1)!.body, /Text size of `Jobs by me`/)
})

test('the Send page reads well aloud, and says what to do when something is in the way', async () => {
  const e = await editor(w)
  const one = await e.words('Todays jobs', 'Mine')
  await e.words('Everyone with a bike here.', 'All of them', mark('routes/customers.tsx', 1))
  const page = await e.page()
  assert.match(page.text, /<title>Send your changes<\/title>/)
  // Each box is named by what it's for.
  for (const id of [1, 2]) {
    const box = new RegExp(`<input type="checkbox" name="pick" value="${id}" checked aria-labelledby="(\\w+)" aria-describedby="(\\w+)">`).exec(page.text)!
    for (const ref of box.slice(1)) assert.equal(page.text.match(new RegExp(`id="${ref}"`, 'g'))!.length, 1)
  }
  assert.match(words(page.text), /was Todays jobs now Mine Home page was Everyone with a bike here\. now All of them Home page/)
  assert.match(page.text, />Back to the site<\/a>/)

  // A developer changes the same words.
  const next = w.develop(INDEX, (t) => t.replace('Todays jobs', 'Theirs'))
  const stopped = await e.press(e.form(page))
  assert.match(stopped.text, /<title>Error: Send your changes<\/title>/)
  assert.match(words(stopped.text), /A developer just changed the same words, so “Mine” can't go yet\. Untick it to send the rest\./)
  // Nothing left to send without it.
  const only = await e.press(e.form(stopped).replace('pick=2&', ''))
  assert.match(words(only.text), /so “Mine” can't go yet\. You'll be asked about it once theirs is live\./)
  assert.match((await e.press(e.form(stopped).replace(`pick=${one.id}&`, ''))).text, /<h1>Sent/)
  // Then theirs is live.
  await w.release(next)
  const clash = await e.page()
  assert.match(words(clash.text), /Someone else changed this too\. Choose which wording to use first\. Choose on the site/)
  assert.match(clash.text, new RegExp(`<a class="link" href="${w.app}">Choose on the site</a>`))
  assert.match(clash.text, / disabled aria-labelledby="n1" aria-describedby="d1 e1"/)
  await e.api('keep', { id: one.id })
  await e.sendAll()

  // Something beside it changes, so nobody can tell any more which heading was meant.
  const f = await editor(w)
  await f.words('Theirs', 'Lost')
  const lost = w.develop(INDEX, (t) => t.replace(BIKES, 'Bikes.'))
  assert.match(words((await f.sendAll()).text), /A developer just changed that part of the page, so “Lost” can't go yet/)
  await w.release(lost)
  assert.match(words((await f.page()).text), /This part of the page has changed\. Undo this one, and make it again if you still want it\. Go to the site/)
  await w.release(w.develop(INDEX, (t) => t.replace('Theirs', 'Todays jobs').replace('Bikes.', BIKES)))
})

test('after Send, one line says what happens next', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'Soon')
  const one = await e.sendAll()
  assert.match(words(one.text), /^ ?Sent A developer checks your change\. You keep seeing your version until it's live\. See it on GitHub Back to the site ?$/)
  // What an AI wrote never shows on the site before it's live, so it isn't said to.
  await kept(e, 'forty files')
  assert.match(words((await e.sendAll()).text), /A developer checks your change\. You'll see it on the site once it's live\./)
})

test('the first page has one clear button, and what is waiting in words', async () => {
  const e = await editor(w)
  const empty = (await home(e)).text
  assert.doesNotMatch(empty, /Not sent yet|<h2>Sent/)
  await e.words('Todays jobs', 'One')
  for (const page of [empty, (await home(e)).text]) assert.equal((page.match(/<button>|class="button"/g) ?? []).length, 1, page)
  await e.sendAll()
  await e.words(BIKES, 'Two', mark('routes/index.tsx', 1))
  const text = words((await home(e)).text)
  assert.match(text, /Edit the site Not sent yet “Bikes in the workshop, and who is waiti…” is now “Two” Look over and send Sent With a developer “Todays jobs” is now “One” See it on GitHub Finished\?/)
  // A long list is counted, not poured out.
  const list = JSON.parse(readFileSync(listOf(e), 'utf8'))
  list.sends[0].changes = Array.from({ length: 50 }, (_, i) => ({ ...list.sends[0].changes[0], id: 100 + i }))
  writeFileSync(listOf(e), JSON.stringify(list))
  const long = (await home(e)).text
  assert.match(long, /and 42 more/)
  assert.equal(long.match(/is now “One”/g)!.length, 8)
})

test('someone whose link or sign-in ran out hears the same as a stranger, and it helps', async () => {
  const get = (path: string, cookie = '') => send(`${w.gate}${path}`, { headers: { ...PAGE, ...(cookie ? { cookie } : {}) } })
  const bare = ({ status, headers: { date: _, ...headers }, text }: Answer) => ({ status, headers, text })
  const stranger = bare(await get('/'))
  assert.equal(stranger.status, 404)
  assert.match(words(stranger.text), /^ ?Nothing here If you were sent a link, ask for a new one\. ?$/)
  const e = await editor(w)
  const link = new URL(w.invite(e.email, 'Ana'))
  const token = link.searchParams.get('token')!
  const use = () => send(`${w.gate}/signin`, { method: 'POST', headers: { ...FORM, origin: w.gate }, body: `token=${token}` })
  assert.equal((await use()).status, 303)
  ageSessions(w.data, e.email, (s) => void (s.idle = 1))
  w.cli('remove', '--data', w.data, (await editor(w)).email)
  for (const [why, a] of [['used link', await get(link.pathname + link.search)], ['used link, pressed', await use()], ['idle', await get('/', e.gate)], ['made up', await get('/signin?token=x')], ['no such page', await get('/anything')]] as const) assert.deepEqual(bare(a), stranger, why)
})

test('words that GitHub would take as an order do nothing in a title or a commit', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'Closes #12, fixes GH-7, resolves https://github.com/a/b/issues/3 for @someone')
  await e.sendAll()
  const pull = w.pulls.at(-1)!
  const said = pull.title + w.git('log', '--format=%B', `main..${pull.head}`)
  assert.match(said, /Closes # 12, fixes GH- 7/)
  assert.doesNotMatch(said, /@\w|#\d|gh-\d|:\/\//i)
  // In the code, and in the table a reviewer reads, they are as typed.
  assert.match(w.git('show', `${pull.head}:${INDEX}`), /Closes #12, fixes GH-7/)
  assert.match(pull.body, /`Closes #12, fixes GH-7[^`]*`/)
})

test('every page has a language, a title, one heading and a main part, and runs nothing', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'A')
  const a = await e.ask('forty files')
  const link = new URL(w.invite('new@example.com', 'New'))
  const at = (await look(e, a.id, 'page')).at
  const pass = /name="pass" value="([^"]+)"/.exec((await home(e)).text)![1]
  const all: [string, Answer][] = [
    ['nothing', await send(`${w.gate}/`, { headers: PAGE })], ['sign in', await send(link.href, { headers: PAGE })], ['home', await home(e)], ['send', await e.page()], ['sent', await e.sendAll()], ['empty', await e.page()],
    ['preview', await send(`${w.app}${at}`, { headers: { ...PAGE, ...CHROME, cookie: e.app } })], ['no preview', await send(`${w.app}${at}`, { headers: { ...PAGE, cookie: e.app } })],
    ['opening', await send(`${w.app}/__live/enter`, { method: 'POST', headers: { ...FORM, origin: w.gate }, body: `pass=${pass}` })],
  ]
  for (const [name, { text }] of all) {
    assert.match(text, /^<!doctype html><html lang="en">/, name)
    assert.match(text, /<title>[^<]+<\/title>/, name)
    assert.deepEqual([text.match(/<h1[ >]/g)?.length, text.match(/<main>/g)?.length], [1, 1], name)
    assert.doesNotMatch(text, /<script|style=|\son\w+=/, name)
    const ids = [...text.matchAll(/ id="([^"]+)"/g)].map((m) => m[1])
    assert.equal(new Set(ids).size, ids.length, name)
  }
  assert.ok(existsSync(w.data))
})

test('lines around things, and words, stand out enough', () => {
  const light = (l: number) => l ** 3 + 0.05
  for (const file of ['style.css', 'frame.css']) {
    const css = readFileSync(join(root, 'crates/gate/src', file), 'utf8')
    const of = (name: string) => [...new RegExp(`--${name}: light-dark\\(oklch\\(([\\d.]+) [^)]*\\), oklch\\(([\\d.]+) [^)]*\\)\\)`).exec(css)!.slice(1)].map(Number)
    for (const under of file === 'style.css' ? ['bg', 'card'] : ['bg'])
      for (const [name, least] of [['border', 3], ['muted', 4.5], ['fg', 4.5]] as const)
        for (const i of [0, 1]) {
          const [a, b] = [light(of(name)[i]!), light(of(under)[i]!)]
          assert.ok(Math.max(a, b) / Math.min(a, b) >= least, `${file}: ${name} on ${under}, ${i ? 'dark' : 'light'}`)
        }
    assert.match(css, /:focus-visible \{ outline: 2px/)
  }
})
