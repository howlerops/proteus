// What becomes of an edit between the page and the pull request: it has to land on what it was made on,
// or not at all, and whatever checks the branch has to notice anything else.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { type World, world } from '../fixture.ts'
import { send, signIn } from './client.ts'

const manifest = JSON.parse(readFileSync(join(import.meta.dirname, '../../examples/workshop/apps/web/dist-live-edit.manifest.json'), 'utf8')) as { id: string; files: string[] }
const PAGE = 'examples/workshop/apps/web/src/routes/customers.tsx'
const AT = '<CardHeader title="Customers" description="Everyone with a bike here." />'
const row = (name: string) => `\n      <p>${name}</p>\n      <button onClick={remove${name}}>Remove</button>`
const file = (path: string) => manifest.files.indexOf(path)
let w: World
let live: string
before(async () => {
  w = await world({ port: 4740 })
  live = w.develop(PAGE, (t) => t.replace(AT, AT + row('Phones') + row('People')))
  await w.release(live)
})
after(() => w.close())

interface Change { id: number; from: string; to: string; clash: string | null; cold: boolean }
interface Answer { id: number; error?: string; texts: { state: string; at: object }[]; state: { version: number; changes: Change[] } }
let people = 0
async function editor() {
  const e = await signIn(send, w, w.invite(`e${people++}@example.com`, 'Ana'))
  const api = async (op: string, body: object = {}) => {
    const a = await send(`${w.app}/__live/api/${op}`, { method: 'POST', headers: { cookie: e.app, origin: w.app, 'content-type': 'application/json' }, body: JSON.stringify({ build: manifest.id, ...body }) })
    return JSON.parse(a.text) as Answer
  }
  const look = async (marks: string[], text: string) => (await api('inspect', { marks, texts: [text] })).texts[0]!
  return {
    ...e, api, look,
    async change(marks: string[], from: string, to: string) {
      const { at } = await look(marks, from)
      const { version } = (await api('state')).state
      return api('change', { edit: { kind: 'words', at, from, to }, route: '/customers', version })
    },
    async send(id: number) {
      const page = (await send(`${w.gate}/send`, { headers: { accept: 'text/html', cookie: e.gate } })).text
      const field = (k: string) => new RegExp(`name="${k}" value="([^"]*)"`).exec(page)![1]
      return send(`${w.gate}/send`, { method: 'POST', headers: { 'content-type': 'application/x-www-form-urlencoded', origin: w.gate, cookie: e.gate }, body: `pick=${id}&token=${field('token')}&version=${field('version')}` })
    },
  }
}

test('a button that a developer adds does not get the words meant for another', async () => {
  const e = await editor()
  const n = file(PAGE)
  const phones = await e.change([`${n}.3`, `${n}.0`], 'Remove', 'Remove phone')
  const people = await e.change([`${n}.5`, `${n}.0`], 'Remove', 'Remove person')
  assert.ok(phones.id && people.id)

  // A third one goes above the second, before that is sent.
  w.develop(PAGE, (t) => t.replace(row('Phones'), row('Phones') + row('Notes')))
  assert.equal((await e.send(people.id)).status, 200)
  const pull = w.pulls.at(-1)!
  const changed = w.git('diff', '-U0', 'main', pull.head).split('\n').filter((l) => /^[+-] /.test(l)).map((l) => l.replace(/\s+/g, ' '))
  assert.deepEqual(changed, ['- <button onClick={removePeople}>Remove</button>', '+ <button onClick={removePeople}>Remove person</button>'])

  // The first one goes, and another that says the same is in its place.
  w.develop(PAGE, (t) => t.replace('onClick={removePhones}', 'onClick={removeAll}'))
  const count = w.pulls.length
  assert.match((await e.send(phones.id)).text, /A developer just changed that part of the page, so “Remove phone” can&#39;t go yet\. You&#39;ll be asked/)
  assert.equal(w.pulls.length, count)
})

test('the page starts by itself, and a change comes separately', async () => {
  const e = await editor()
  const nav = file('examples/workshop/apps/web/src/nav.ts')
  const made = await e.change([`${file('examples/workshop/apps/web/src/routes/__root.tsx')}.3`], 'Custmers', 'Customers now')
  assert.equal(made.state.changes[0]!.cold, false)
  // Worked out once and kept, as it takes a while for a long list.
  assert.ok(readdirSync(join(w.data, 'lists')).some((f) => /Customers now.*"cold":false/.test(readFileSync(join(w.data, 'lists', f), 'utf8'))))
  const get = (path: string, cookie = e.app) => send(`${w.app}/__live/${path}`, { headers: { cookie } })
  const start = await get(`start.js?build=${manifest.id}`)
  assert.match(start.text, /__LEQ__\?\?=\[\]/)
  assert.doesNotMatch(start.text, /Customers now/)
  const patch = await get(`patch.js?build=${manifest.id}`)
  assert.match(patch.text, /Customers now/)
  // Without the first script this one does nothing, and neither is for a page from another release.
  assert.doesNotMatch(patch.text, /\?\?=/)
  for (const path of ['start.js?build=other', 'patch.js?build=other']) assert.equal((await get(path)).status, 404, path)
  for (const path of [`start.js?build=${manifest.id}`, `patch.js?build=${manifest.id}`]) assert.equal((await get(path, '')).status, 404, path)
  const page = (await send(`${w.app}/`, { headers: { accept: 'text/html', 'sec-fetch-dest': 'document', cookie: e.app } })).text
  assert.ok(page.indexOf('/__live/start.js') > 0 && page.indexOf('/__live/start.js') < page.indexOf('/__live/patch.js') && page.indexOf('/__live/patch.js') < page.indexOf('type="module"'), page)

  // Undone, and a page that still shows it is told what was there.
  await e.api('undo', { id: made.id })
  assert.doesNotMatch((await get('patch.js')).text, /tabs/)
  assert.match((await get(`patch.js?have=${encodeURIComponent(JSON.stringify({ [nav]: ['tabs'] }))}`)).text, /Custmers/)
})

test('says what it can’t change, and what will only show later', async () => {
  const e = await editor()
  const jobs = file('examples/workshop/apps/web/src/routes/index.tsx')
  // A record that says what a column is called.
  const n = file(PAGE)
  const cell = w.git('show', `${live}:${PAGE}`).split('<td')[0]!.match(/<[A-Za-z]/g)!.length
  assert.equal((await e.look([`${n}.${cell}`], 'Phone')).state, 'unsure')
  assert.equal((await e.look([`${jobs}.0`], 'Ines Okafor')).state, 'data')
  assert.equal((await e.look([`${jobs}.0`], 'The workshop did not answer')).state, 'code')
  const reports = file('examples/workshop/apps/web/src/routes/reports.tsx')
  const made = await e.change([`${reports}.2`], 'Nothing to show yet.', 'Soon.')
  assert.equal(made.state.changes[0]!.cold, true)
})

test('the check on a branch looks at what it changes, and at everything it changes', () => {
  const dir = mkdtempSync(join(tmpdir(), 'proteus-check-'))
  const git = (...args: string[]) => execFileSync('git', ['-c', 'user.name=Dev', '-c', 'user.email=dev@example.com', ...args], { cwd: dir, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim()
  const put = (path: string, text: string) => (writeFileSync(join(dir, path), text), git('add', path))
  const commit = () => (git('commit', '-qm', 'x'), git('rev-parse', 'HEAD'))
  const says = (base: string, head: string) => {
    const a = w.cli('check', '--repo', dir, base, head)
    return a.out ? `${a.code} ${(JSON.parse(a.out) as { level: string }).level}` : `${a.code} ${a.err}`
  }
  const link = (mode: string, id: string, path: string) => git('update-index', '--add', '--cacheinfo', `${mode},${id},${path}`)
  try {
    git('init', '-q', '-b', 'main')
    put('a.tsx', 'export const A = () => <b className="p-2">Helo</b>\n')
    put('b.ts', 'export const b = 1\n')
    put('.gitmodules', '[submodule "dep"]\n\tpath = dep\n\turl = https://example.com/dep\n\tignore = all\n')
    link('160000', '1'.repeat(40), 'dep')
    // Where a link points can be made to read like code.
    writeFileSync(join(dir, 'to'), '<b title="a"/>')
    link('120000', git('hash-object', '-w', 'to'), 'c.tsx')
    const base = commit()
    const on = (name: string, change: () => void) => (git('checkout', '-qf', '-B', name, base), change(), commit())

    on('typo', () => put('a.tsx', 'export const A = () => <b className="p-2">Hello</b>\n'))
    git('checkout', '-qf', 'main')
    put('b.ts', 'export const b = 2\n')
    put('proteus.json', '{ "words": ["-label"] }')
    commit()
    // The code moved on after it branched off. That isn't the branch's doing.
    assert.equal(says('main', 'typo'), '0 words')
    // Merged the other way, it would be.
    assert.equal(says('typo', 'main'), '2 code')

    on('twice', () => put('a.tsx', 'export const A = () => <b className="p-2" className="fixed inset-0">Helo</b>\n'))
    assert.equal(says('main', 'twice'), '2 code')
    on('runnable', () => git('update-index', '--chmod=+x', 'a.tsx'))
    assert.equal(says('main', 'runnable'), '2 code')
    on('submodule', () => link('160000', '2'.repeat(40), 'dep'))
    assert.equal(says('main', 'submodule'), '2 code')
    writeFileSync(join(dir, 'to'), '<b title="b"/>')
    on('link', () => link('120000', git('hash-object', '-w', 'to'), 'c.tsx'))
    assert.equal(says('main', 'link'), '2 code')
    // The rules are the ones on main now, not those it branched off with.
    on('label', () => put('d.ts', "export const d = { label: 'x' }\n"))
    git('checkout', '-qf', '-B', 'main', 'label')
    put('proteus.json', '{ "words": ["-label"] }')
    commit()
    git('checkout', '-qf', '-B', 'relabel', 'label')
    put('d.ts', "export const d = { label: 'y' }\n")
    commit()
    assert.equal(says('main', 'relabel'), '2 code')
    // Nothing in common, so nothing to compare with.
    git('checkout', '-qf', '--orphan', 'other')
    commit()
    assert.equal(says('main', 'other'), '2 code')
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})
