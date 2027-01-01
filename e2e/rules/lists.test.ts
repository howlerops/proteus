// Someone's list: what may be put on it, what is shown of it, and how long they stay signed in.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { type World, world } from '../fixture.ts'
import { ageSessions, send } from './client.ts'
import { editor, INDEX, manifest, mark, PAGE } from './people.ts'

const looks = [
  { name: 'Text size', options: [{ name: 'Small', class: 'text-sm' }, { name: 'Huge', class: 'text-9xl' }] },
  { name: 'Ghost', options: [{ name: 'None', class: 'no-such-rule' }] },
]
let w: World
before(async () => void (w = await world({ port: 4765, files: { 'proteus.json': JSON.stringify({ looks }) }, manifest: { classes: ['text-sm', 'font-bold'] } })))
after(() => w.close())

const listOf = (email: string) => join(w.data, 'lists', `${createHash('sha256').update(email).digest('base64url')}.json`)
const now = () => Math.floor(Date.now() / 1000)

test('the team’s proteus.json counts, and only styles this build has rules for are offered', async () => {
  const e = await editor(w)
  const { state } = await e.api('state')
  assert.deepEqual(state.looks, [{ name: 'Text size', options: [{ name: 'Small', class: 'text-sm' }] }])
  const at = { ...((await e.at('Todays jobs')).at as object), place: { in: 'class' }, slot: 0 }
  const look = (name: string, to: string) => e.api('change', { edit: { kind: 'look', at, look: name, from: null, to }, route: '/', version: 0 })
  for (const [name, to] of [['Text size', 'text-9xl'], ['Ghost', 'no-such-rule'], ['Text weight', 'font-bold'], ['Text size', 'font-bold']] as const) {
    const r = await look(name, to)
    assert.equal(r.status, 409, `${name} ${to}`)
    assert.ok(r.error)
  }
  assert.equal((await e.api('state')).state.changes.length, 0)
})

test('a change made on an old list is turned away', async () => {
  const e = await editor(w)
  const { at } = await e.at('Todays jobs')
  const change = (to: string, version: number) => e.api('change', { edit: { kind: 'words', at, from: 'Todays jobs', to }, route: '/', version })
  assert.equal((await change('One', 0)).status, 200)
  const late = await change('Two', 0)
  assert.deepEqual([late.status, /changed in another window/.test(late.error!)], [409, true])
  assert.deepEqual((await e.api('state')).state.changes.map((c) => c.to), ['One'])
})

test('an edit to a file that isn’t part of the build is turned away', async () => {
  const e = await editor(w)
  const { at } = await e.at('Todays jobs')
  for (const path of ['examples/workshop/apps/web/vite.config.ts', 'examples/workshop/package.json', 'proteus.json', '../people.json', '/etc/passwd', `./${INDEX}`, 'nothing.tsx']) {
    const r = await e.api('change', { edit: { kind: 'words', at: { ...at, path }, from: 'Todays jobs', to: 'x' }, route: '/', version: 0 })
    assert.equal(r.status, 409, path)
  }
  assert.equal((await e.api('state')).state.changes.length, 0)
  // One that got onto the list some other way still can't be sent.
  await e.words('Todays jobs', 'Mine')
  const saved = JSON.parse(readFileSync(listOf(e.email), 'utf8'))
  saved.set.changes[0].edit.at.path = 'examples/workshop/apps/web/vite.config.ts'
  writeFileSync(listOf(e.email), JSON.stringify(saved))
  const from = w.pulls.length
  assert.doesNotMatch((await e.sendAll()).text, /<h1>Sent/)
  assert.equal(w.pulls.length, from)
})

test('a damaged list is left as it is, for someone to look at', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'Mine')
  for (const damage of ['{"set":{"base":"x"', '', '[]', '{}', '{"set":4}']) {
    writeFileSync(listOf(e.email), damage)
    assert.equal((await e.api('state')).status, 500, damage)
    assert.equal((await e.page()).status, 500)
    assert.equal((await e.api('undo', { id: 1 })).status, 500)
    assert.equal(readFileSync(listOf(e.email), 'utf8'), damage)
  }
})

test('words with markup in them are words on the gate’s pages', async () => {
  const e = await editor(w)
  const nasty = '<img src=x onerror=alert(1)> & "quotes" \'too\' </span>'
  await e.words('Todays jobs', nasty)
  for (const page of [await e.page(), await send(`${w.gate}/`, { headers: { ...PAGE, cookie: e.gate } })]) assert.doesNotMatch(page.text, /<img|onerror=alert\(1\)>/)
  const shown = (await e.page()).text
  assert.ok(shown.includes('&lt;img src=x onerror=alert(1)&gt; &amp; &quot;quotes&quot; &#39;too&#39; &lt;/span&gt;'), shown)
})

test('the Send page ticks what it was asked to: all, some or none', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'One')
  await e.words('Bikes in the workshop, and who is waiting for them.', 'Two', mark('routes/index.tsx', 1))
  const ticked = async (q: string) => [...(await e.page(q)).text.matchAll(/value="(\d+)" checked/g)].map((m) => Number(m[1]))
  assert.deepEqual(await ticked(''), [1, 2])
  assert.deepEqual(await ticked('?pick=2'), [2])
  assert.deepEqual(await ticked('?pick='), [])
  assert.deepEqual(await ticked('?pick=x'), [])
})

test('a question the gate doesn’t know isn’t answered as if they were signed out', async () => {
  const e = await editor(w)
  const r = await e.api('teleport')
  assert.deepEqual([r.status, !!r.error], [400, true])
  assert.equal((await e.api('state', { more: 'x'.repeat(64 * 1024) })).status, 413)
  // Anyone else still gets what any missing file gives.
  const visitor = await send(`${w.app}/__live/api/teleport`, { method: 'POST', headers: { origin: w.app, 'content-type': 'application/json' }, body: '{}' })
  assert.equal(visitor.status, 404)
})

test('half an hour without work ends it, a timer isn’t work, and the page knows how long is left', async () => {
  const e = await editor(w)
  const timer = async () => JSON.parse((await send(`${w.app}/__live/api/state?watch`, { method: 'POST', headers: { cookie: e.app, origin: w.app, 'content-type': 'application/json' }, body: JSON.stringify({ build: manifest.id }) })).text).state.left as number
  const near = (n: number, want: number) => assert.ok(Math.abs(n - want) <= 2, `${n} instead of ${want}`)
  near((await e.api('state')).state.left, 30 * 60)
  // Work in the last minute isn't written down each time, so make it a while ago.
  ageSessions(w.data, e.email, (s) => void (s.idle -= 20 * 60))
  near(await timer(), 10 * 60)
  near(await timer(), 10 * 60)
  assert.equal((await send(`${w.app}/__live/api/alive?x`, { headers: { cookie: e.app } })).status, 405)
  const idle: number[] = []
  ageSessions(w.data, e.email, (s) => void idle.push(s.idle - now()))
  assert.ok(idle.every((i) => i <= 10 * 60 + 1), idle.join())
  // Work starts it again, at exactly half an hour from now, on both addresses.
  near((await e.api('state')).state.left, 30 * 60)
  idle.length = 0
  ageSessions(w.data, e.email, (s) => void idle.push(s.idle - now()))
  assert.equal(idle.length, 2)
  for (const i of idle) near(i, 30 * 60)
  // Close to the last hour's end, that is what counts.
  ageSessions(w.data, e.email, (s) => void (s.ends = now() + 300))
  near((await e.api('state')).state.left, 300)
})

test('a change to the rules isn’t passed by the new rules, or as words and styles', async () => {
  // A branch that approves a style and uses it.
  const base = w.git('rev-parse', 'main')
  w.develop(INDEX, (t) => t.replace('text-3xl font-bold', 'text-3xl font-bold hidden'))
  const styled = w.git('rev-parse', 'main')
  w.develop('proteus.json', () => JSON.stringify({ looks: [{ name: 'Seen', options: [{ name: 'No', class: 'hidden' }] }] }))
  const both = w.git('rev-parse', 'main')
  const check = (a: string, b: string) => w.cli('check', '--repo', w.remote, a, b)
  assert.equal(check(base, styled).code, 2)
  assert.equal(check(base, both).code, 2)
  const undone = w.develop(INDEX, (t) => t.replace(' hidden', ''))
  assert.equal(check(both, undone).code, 0, 'once the rules are in, they count')
  assert.equal(check(base, undone).code, 2, 'the rules themselves are never words or styles')
  const bad = w.develop('proteus.json', () => '{')
  assert.notEqual(check(bad, undone).code, 0)
})
