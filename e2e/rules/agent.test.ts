// Limits on an agent and on the build it leads to, with a stand-in for each that breaks them on purpose.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { userInfo } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { confines, gateBinary, type World, world } from '../fixture.ts'
import { send } from './client.ts'
import { editor } from './people.ts'

const root = join(import.meta.dirname, '../..')
const held = { skip: !confines && !process.env.CI && 'this kernel can’t confine programs' }
let w: World
before(async () => void (w = await world({ port: 4780, ask: { build: [process.execPath, join(root, 'e2e/agent/build.ts')], minutes: 0.12 } })))
after(() => w.close())

const sleep = (ms: number) => new Promise((ok) => setTimeout(ok, ms))
const jobs = () => (existsSync(join(w.data, 'ask/jobs')) ? readdirSync(join(w.data, 'ask/jobs')) : [])
const builds = () => (existsSync(join(w.data, 'ask/out')) ? readdirSync(join(w.data, 'ask/out')) : [])
const look = (e: { app: string }, id: number) => send(`${w.app}/__live/look/${id}`, { headers: { cookie: e.app } })

test('a hostile build can’t get out either', held, async () => {
  assert.ok(confines, 'the machine that runs these for real has to confine programs')
  const e = await editor(w)
  assert.equal((await e.ask('a build that gets out')).step, 'ready')
  assert.equal(builds().length, 1)
  const got = JSON.parse(readFileSync(join(w.data, 'ask/out', builds()[0]!, 'index.html'), 'utf8')) as Record<string, string>
  assert.equal(got['write here'], 'worked')
  assert.equal(got.secrets, 'none')
  const rest = Object.entries(got).filter(([k]) => k !== 'write here' && k !== 'secrets')
  assert.equal(rest.length, 11)
  for (const [k, v] of rest) assert.match(v, /^refused \((EACCES|EPERM)\)$/, k)
  assert.deepEqual(w.outside, [])
})

test('a link in what a build made is never served', async () => {
  const e = await editor(w)
  for (const text of ['a build that links', 'a build that links a folder']) {
    const before = builds().length
    const a = await e.ask(text)
    assert.deepEqual([a.step, a.files], ['failed', 0])
    assert.equal((await look(e, a.id)).status, 404)
    assert.equal(builds().length, before)
  }
  assert.match(w.log(), /made something that isn't a file/)
})

test('an agent or a build that takes too long is stopped', async () => {
  const [a, b] = [await editor(w), await editor(w)]
  const from = performance.now()
  const all = await Promise.all([a.ask('take your time'), b.ask('a build that stalls')])
  for (const x of all) assert.deepEqual([x.step, /took too long/.test(x.note)], ['failed', true], x.note)
  assert.ok(performance.now() - from < 20_000)
  for (let i = 0; i < 50 && jobs().length; i++) await sleep(100)
  assert.deepEqual(jobs(), [])
})

test('two run at once, and the third waits its turn', async () => {
  const all = [await editor(w), await editor(w), await editor(w)]
  for (const e of all) assert.ok((await e.api('ask', { text: 'take your time', route: '/', marks: [], seen: [] })).id)
  await sleep(2000)
  assert.equal(jobs().length, 2)
  for (const e of all) assert.equal((await e.api('state')).state.asks[0]!.step, 'working')
  // One is stopped, which makes room.
  const stop = async (e: (typeof all)[number]) => {
    const [x] = (await e.api('state')).state.asks
    if (x) await e.api('drop', { id: x.id })
  }
  const working = async () => {
    const steps = await Promise.all(all.map(async (e) => (await e.api('state')).state.asks[0]?.step))
    return steps.filter((x) => x === 'working').length
  }
  await stop(all[0]!)
  await sleep(1500)
  assert.deepEqual([jobs().length, await working()], [2, 2])
  for (const e of all.slice(1)) await stop(e)
  for (let i = 0; i < 80 && jobs().length; i++) await sleep(100)
  assert.deepEqual(jobs(), [])
})

test('forty files are fine, one more or a huge one isn’t', async () => {
  const e = await editor(w)
  const fine = await e.ask('forty files')
  assert.deepEqual([fine.step, fine.files], ['ready', 40])
  const many = await e.ask('forty-one files')
  const big = 'That was too big for one go. Ask for a smaller part.'
  assert.deepEqual([many.step, many.files, many.note], ['failed', 0, big])
  const huge = await e.ask('a huge file')
  assert.deepEqual([huge.step, huge.files, huge.note], ['failed', 0, big])
  for (const why of [/changed too many files: 41/, /made \S+big\.ts too big/]) assert.match(w.log(), why)
})

test('the result is safe before the clearing up starts', async () => {
  const e = await editor(w)
  assert.equal((await e.ask('leave a mess')).step, 'ready')
  assert.equal(jobs().length, 1, 'its scratch folder was cleared first')
  // Nor does that keep them from asking for the next thing.
  assert.ok((await e.api('ask', { text: 'forty files', route: '/', marks: [], seen: [] })).id)
  for (let i = 0; i < 100 && jobs().length; i++) await sleep(100)
  assert.deepEqual(jobs(), [])
})

test('a gate that is killed takes its agents with it, and says so when it’s back', held, async () => {
  const e = await editor(w)
  void e.ask('keep ticking').catch(() => {})
  const homes = join(w.data, 'ask/home')
  const ticks = () => readdirSync(homes).map((h) => join(homes, h, 'ticks')).filter((f) => existsSync(f)).map((f) => statSync(f).size)
  for (let i = 0; i < 100 && !ticks().length; i++) await sleep(50)
  assert.equal(ticks().length, 1)
  await w.kill()
  await sleep(1000)
  const then = ticks()
  await sleep(500)
  assert.deepEqual(ticks(), then)
  await w.restart()
  assert.deepEqual(jobs(), [])
  const [a] = (await e.api('state')).state.asks
  assert.deepEqual([a!.step, /cut off/.test(a!.note)], ['failed', true])
})

/** As a service that systemd has handed its own control group, which takes an administrator. */
const service = (...run: string[]) => spawnSync('sudo', ['-n', 'systemd-run', '--quiet', '--pipe', '--wait', '-p', 'Delegate=yes', '-p', `User=${userInfo().username}`, '--', ...run], { encoding: 'utf8', timeout: 30_000 })
/** The workflow sets this where the test has to run, so that a change to the machine can't quietly skip it. */
const must = process.env.PROTEUS_CONTROL_GROUPS === 'required'
const probe = must || process.env.CI ? service('sh', '-c', 'grep -q memory "/sys/fs/cgroup$(sed -n s/^0:://p /proc/self/cgroup)/cgroup.controllers"') : undefined
const delegated = probe?.status === 0

test('with a control group of its own, the kernel stops it at the limit', { skip: !must && !delegated && 'this machine gives out no control groups' }, () => {
  assert.ok(delegated, `this machine has to give out control groups, and doesn't: ${probe?.error ?? probe?.stderr}`)
  // Each stays under the limit for one program. Together they don't. Node itself needs a few hundred to start.
  const hog = `for (let i = 0; i < 4; i++) require('child_process').spawn(process.execPath, ['-e', 'globalThis.x = [1, 2].map(() => Buffer.alloc(2e8, 1)); setTimeout(() => {}, 9000)']); setTimeout(() => {}, 9000)`
  const r = service('sh', '-c', `set -e
own="/sys/fs/cgroup$(sed -n s/^0:://p /proc/self/cgroup)"
mkdir "$own/gate"
# "0" is whoever writes it. systemd would turn the usual two dollar signs into one.
echo 0 > "$own/gate/cgroup.procs"
# systemd may still have a helper of its own in there for a moment.
for i in 1 2 3 4 5 6 7 8 9; do echo "+memory +pids" > "$own/cgroup.subtree_control" && break; sleep 0.2; done
code=0
"$0" confined --group "$own" --megabytes 1200 --read "$3" -- "$1" -e "$2" || code=$?
ls -d "$own"/ask-* 2>/dev/null && echo "left a group behind"
exit $code`, gateBinary, process.execPath, hog, join(process.execPath, '../..'))
  assert.equal(r.status, 97, r.stdout + r.stderr)
  assert.match(r.stdout + r.stderr, /it reached 1200 MB of memory/)
  assert.doesNotMatch(r.stdout, /left a group behind/)
})

test('a link put in the place of a folder while the gate reads leads nowhere', held, async () => {
  const other = join(w.data, '../other')
  mkdirSync(other)
  writeFileSync(join(other, 'config.js'), 'export const secret = "only for this machine"\n')
  const e = await editor(w)
  for (let i = 0; i < 4; i++) {
    const a = await e.ask(`reach into ${other} ${i}`)
    assert.ok(['ready', 'failed'].includes(a.step))
    for (const f of readdirSync(join(w.data, 'lists'))) assert.doesNotMatch(readFileSync(join(w.data, 'lists', f), 'utf8'), /only for this machine/)
  }
})

test('pipes in the place of files hold up nobody', held, async () => {
  const e = await editor(w)
  const t = Date.now()
  const a = await Promise.race([e.ask('put pipes where files were'), sleep(20_000)])
  assert.ok(a, 'still at it')
  assert.equal(a.step, 'failed')
  assert.ok(Date.now() - t < 20_000)
  for (let i = 0; i < 100 && jobs().length; i++) await sleep(100)
  assert.deepEqual(jobs(), [])
})

test('folders without end don’t end the gate', held, async () => {
  const e = await editor(w)
  await e.ask('dig deep')
  for (let i = 0; i < 100 && jobs().length; i++) await sleep(100)
  assert.equal((await send(`${w.app}/`)).status, 200)
  assert.match(w.log(), /home folder grew past 2048 MB, or couldn't be looked through, so it was emptied/)
  assert.equal((await e.ask('show how late')).step, 'ready')
})
