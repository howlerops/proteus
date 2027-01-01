// Send, when things go wrong around it: a slow remote, a code host that says no, an edit or a second
// press in the middle, and a long list. Nothing may get lost, and nothing may go twice.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { type World, world } from '../fixture.ts'
import { send, listOf } from './client.ts'
import { editor, INDEX, mark, PAGE } from './people.ts'

const LINES = 120
const BIKES = 'Bikes in the workshop, and who is waiting for them.'
const PARTS = 'examples/workshop/packages/ui/src/badge.tsx'
const long = `export const Badge = () => (\n  <div>\n${Array.from({ length: LINES }, (_, i) => `    <p className="p-2 text-sm">Line number ${i}</p>`).join('\n')}\n  </div>\n)\n`
const bin = mkdtempSync(join(tmpdir(), 'proteus-git-'))
const git = execFileSync('which', ['git'], { encoding: 'utf8' }).trim()
// Counts every call, and fails the ones that read files while a file called `fail` is there.
writeFileSync(join(bin, 'git'), `#!/bin/sh
echo "$*" >> ${bin}/calls
if [ -e ${bin}/fail ]; then case "$*" in *cat-file*) echo "fork: Resource temporarily unavailable" >&2; exit 128;; esac; fi
exec ${git} "$@"
`, { mode: 0o755 })
const env = { PATH: `${bin}:${process.env.PATH}` }

let w: World
let alone: World
before(async () => {
  w = await world({ port: 4760, env, files: { [PARTS]: long } })
  alone = await world({ port: 4761, host: false })
})
after(() => {
  w.close()
  alone.close()
  rmSync(bin, { recursive: true })
})

const branches = (x: World) => x.git('branch', '--list', 'proteus/*', '--format=%(refname:short)').split('\n').filter(Boolean)
const text = (html: string) => html.replace(/<head>.*?<\/head>/s, '').replace(/<[^>]+>/g, ' ').replace(/&#39;/g, "'").replace(/\s+/g, ' ')

test('without a code host it says what happened, and names the branch', async () => {
  const e = await editor(alone)
  await e.words('Todays jobs', "Today's jobs")
  const done = text((await e.sendAll()).text)
  const [branch] = branches(alone)
  assert.ok(branch)
  assert.match(done, new RegExp(`Your change is saved as a branch called ${branch} ?\\. Nobody has been told yet`))
  assert.doesNotMatch(done, /with a developer/)
  assert.match(text((await send(`${alone.gate}/`, { headers: { ...PAGE, cookie: e.gate } })).text), new RegExp(`On the branch ${branch}\\. Give a developer that name “Todays jobs” is now “Today's jobs”`))
  assert.match(alone.git('show', `${branch}:${INDEX}`), /Today's jobs/)
})

test('when GitHub says no, the log has its reason, the person a true sentence, and trying again leaves one branch', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', "Today's jobs")
  await e.words(BIKES, 'Bikes, and who waits for them.', mark('routes/index.tsx', 1))
  const from = branches(w).length
  const no = [
    [401, { message: 'Bad credentials' }, /no longer accepts this site's sign-in/],
    [403, { message: 'Resource not accessible by personal access token' }, /doesn't let this site open requests/],
    [404, { message: 'Not Found' }, /can't find the project/],
    [422, { message: 'Validation Failed', errors: [{ field: 'base', code: 'invalid' }] }, /turned the request down/],
    [502, { message: 'Server Error' }, /GitHub had a problem/],
  ] as const
  for (const [status, body, why] of no) {
    w.github.next = { status, body }
    const said = text((await e.sendAll()).text)
    assert.match(said, /Nobody has been asked to check this yet/)
    assert.match(said, why)
    assert.match(said, /still in your list/)
    assert.doesNotMatch(said, /credentials|token|Validation|40\d|422|502/)
    assert.ok(w.log().includes(`GitHub answered ${status}: ${body.message}`), w.log())
    assert.equal(branches(w).length, from + 1, `after ${status}`)
  }
  assert.match(w.log(), /"field":"base"/)
  assert.equal(w.pulls.length, 0)
  // Then only one of the two goes, on the same branch, which holds nothing of the other.
  const { state } = await e.api('state')
  assert.ok(state.changes.every((c) => !c.sent))
  const form = (await e.form(await e.page(`?pick=${state.changes[1]!.id}`)))
  assert.match((await e.press(form)).text, /<h1>Sent/)
  assert.deepEqual([w.pulls.length, branches(w).length], [1, from + 1])
  assert.equal(w.git('log', '--format=%s', `main..${w.pulls[0]!.head}`), 'Change “Bikes in the workshop, and who is waiti…” to “Bikes, and who waits for them.”')
  // The other goes on a branch of its own.
  assert.match((await e.sendAll()).text, /<h1>Sent/)
  assert.deepEqual([w.pulls.length, branches(w).length], [2, from + 2])
})

test('a pull request whose answer got lost is found again, not opened twice', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'Jobs of the day')
  const from = w.pulls.length
  w.github.next = 'opens it, and the answer gets lost'
  assert.match(text((await e.sendAll()).text), /GitHub didn't answer/)
  assert.match((await e.sendAll()).text, new RegExp(`<h1>Sent.*/pull/${from + 1}"`))
  assert.equal(w.pulls.length, from + 1)
})

test('a branch that someone took over is left alone', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'Jobs for now')
  const before = branches(w)
  w.github.next = { status: 500, body: {} }
  await e.sendAll()
  const [mine] = branches(w).filter((b) => !before.includes(b))
  w.git('update-ref', `refs/heads/${mine}`, 'main')
  assert.match((await e.sendAll()).text, /<h1>Sent/)
  assert.equal(w.git('rev-parse', mine!), w.git('rev-parse', 'main'))
  assert.notEqual(w.pulls.at(-1)!.head, mine)
})

test('while a Send is under way the list stays free, and an edit in the middle is neither lost nor sent twice', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'First words')
  await e.words(BIKES, 'Other words', mark('routes/index.tsx', 1))
  const from = w.pulls.length
  const form = e.form(await e.page())
  const real = w.slowFetch(2500)
  let over = false
  const going = e.press(form).then((r) => ((over = true), r))
  await w.fetching()
  const at = performance.now()
  assert.equal((await e.words('First words', 'Second words')).status, 200)
  assert.ok(performance.now() - at < 1000, 'the other tab waited')
  assert.ok(!over)
  assert.match((await going).text, /<h1>Sent/)
  real()
  const { changes } = (await e.api('state')).state
  assert.deepEqual(changes.map((c) => [c.to, !!c.sent]), [['Second words', false], ['Other words', true]])
  assert.match(w.git('show', `${w.pulls[from]!.head}:${INDEX}`), /First words/)
  // What they have now goes next, and only that.
  assert.match((await e.sendAll()).text, /<h1>Sent/)
  assert.equal(w.pulls.length, from + 2)
  assert.equal(w.git('log', '--format=%s', `main..${w.pulls.at(-1)!.head}`), 'Change “Todays jobs” to “Second words”')
})

test('Send pressed twice at once sends once', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'Only once')
  const from = w.pulls.length
  const form = e.form(await e.page())
  const real = w.slowFetch(500)
  const all = await Promise.all([e.press(form), e.press(form), e.press(form)])
  real()
  assert.equal(all.filter((a) => /<h1>Sent/.test(a.text)).length, 1)
  assert.equal(all.filter((a) => /Your list changed since you opened this page/.test(a.text)).length, 2)
  assert.equal(w.pulls.length, from + 1)
  assert.equal((await e.api('state')).state.sends.length, 1)
})

test('a long list in one long file goes in a few steps, with one commit for each change', async () => {
  const e = await editor(w)
  const first = await e.at('Line number 0', mark('ui/src/badge.tsx', 1))
  assert.equal(first.state, 'words')
  await e.words('Line number 0', 'New line 0', mark('ui/src/badge.tsx', 1))
  const file = listOf(w.data, e.email)
  const list = JSON.parse(readFileSync(file, 'utf8')) as { set: { next: number; version: number; changes: { id: number; edit: { at: { ord: number }; from: string; to: string } }[] } }
  const [one] = list.set.changes
  const n = 100
  list.set.changes = Array.from({ length: n }, (_, i) => ({ ...one!, id: i + 1, edit: { ...one!.edit, at: { ...one!.edit.at, ord: one!.edit.at.ord + i }, from: `Line number ${i}`, to: `New line ${i}` } }))
  list.set.next = n + 1
  writeFileSync(file, JSON.stringify(list))
  const form = e.form(await e.page())
  rmSync(join(bin, 'calls'))
  const at = performance.now()
  assert.match((await e.press(form)).text, /A developer checks your 100 changes\./)
  const took = performance.now() - at
  const calls = readFileSync(join(bin, 'calls'), 'utf8').trim().split('\n')
  // It took five for every change before, and 55 seconds.
  assert.ok(calls.length <= 15, `${calls.length} calls to git`)
  assert.ok(took < 15_000, `${took} ms`)
  const head = w.pulls.at(-1)!.head
  assert.equal(w.git('rev-list', '--count', `main..${head}`), String(n))
  assert.equal(w.git('diff', '--numstat', 'main', head), `${n}\t${n}\t${PARTS}`)
  assert.equal(w.git('diff', '--numstat', `${head}~41`, `${head}~40`), `1\t1\t${PARTS}`)
})

test('hooks in the gate’s clone never run', async () => {
  const ran = join(bin, 'hooked')
  const hooks = ['pre-push', 'pre-commit', 'post-commit', 'reference-transaction', 'post-index-change', 'post-merge', 'commit-msg'].map((h) => join(w.clone, '.git/hooks', h))
  for (const h of hooks) writeFileSync(h, `#!/bin/sh\necho ran >> ${ran}\nexit 1\n`, { mode: 0o755 })
  // They do run for anyone else, so this proves something.
  assert.throws(() => execFileSync('git', ['push', '-q', 'origin', 'HEAD:refs/heads/by-hand'], { cwd: w.clone, stdio: 'ignore' }))
  assert.ok(existsSync(ran))
  rmSync(ran)
  const e = await editor(w)
  await e.words('Todays jobs', 'No hooks')
  assert.match((await e.sendAll()).text, /<h1>Sent/)
  assert.ok(!existsSync(ran))
  for (const h of hooks) rmSync(h)
})

test('when Git fails for a moment, nothing is decided on it, and nothing of it stays', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'Kept words')
  const next = w.develop('examples/workshop/README.md', (t) => `${t}\nMore.\n`)
  // A new release starts with nothing read yet.
  await w.release(next)
  const saved = readFileSync(listOf(w.data, e.email), 'utf8')
  const fail = join(bin, 'fail')
  writeFileSync(fail, '')
  for (const op of ['state', 'inspect']) {
    const r = await e.api(op, { marks: [mark('routes/index.tsx', 0)], texts: ['Todays jobs'] })
    assert.equal(r.status, 500, op)
    assert.match(r.error!, /nothing changed/)
  }
  assert.equal(readFileSync(listOf(w.data, e.email), 'utf8'), saved)
  // It won't start on rules it couldn't read, because the defaults would let more through.
  await assert.rejects(w.restart(), /the gate stopped/)
  rmSync(fail)
  await w.restart()
  const { state } = await e.api('state')
  assert.deepEqual(state.changes.map((c) => [c.to, c.clash]), [['Kept words', null]])
  assert.equal((await e.at('Kept words')).state, 'words')
  // The same in the middle of a Send.
  const form = e.form(await e.page())
  const from = w.pulls.length
  writeFileSync(fail, '')
  assert.match(text((await e.press(form)).text), /didn't go through, and your changes are still here/)
  rmSync(fail)
  assert.equal(w.pulls.length, from)
  assert.match((await e.sendAll()).text, /<h1>Sent/)
})

test('a gate that is told to stop lets a Send finish first', async () => {
  const e = await editor(w)
  await e.words('Todays jobs', 'Jobs for the restart')
  const before = w.pulls.length
  // Longer than the gate waits for anything else.
  const usual = w.slowFetch(7000)
  const form = e.form(await e.page())
  const going = e.press(form).catch(() => undefined)
  await w.fetching()
  await w.restart()
  await going
  usual()
  assert.equal(w.pulls.length, before + 1)
  const { state } = await e.api('state')
  assert.equal(state.sends.length, 1)
  assert.ok(state.changes.every((c) => c.sent))
})
