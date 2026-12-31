// Asking an agent for a change, over plain HTTP: what it is told, what it may touch, and what is kept.
import assert from 'node:assert/strict'
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { execFile, spawnSync } from 'node:child_process'
import net from 'node:net'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { confines, gateBinary, type World, world } from '../fixture.ts'
import { send, signIn } from './client.ts'

const FORM = { 'content-type': 'application/x-www-form-urlencoded' }
const manifest = JSON.parse(readFileSync(join(import.meta.dirname, '../../examples/workshop/apps/web/dist-live-edit.manifest.json'), 'utf8')) as { id: string; files: string[] }
const mark = (file: string, n: number) => `${manifest.files.findIndex((f) => f.endsWith(file))}.${n}`
interface Ask { id: number; text: string; step: string; note: string; files: number; sent: string | null }

let w: World
before(async () => void (w = await world({ port: 4730 })))
after(() => w.close())

let people = 0
async function editor() {
  const email = `a${people++}@example.com`
  const { gate, app } = await signIn(send, w, w.invite(email, 'Ana'))
  const api = async (op: string, body: object = {}) => {
    const r = await send(`${w.app}/__live/api/${op}`, { method: 'POST', headers: { cookie: app, origin: w.app, 'content-type': 'application/json' }, body: JSON.stringify({ build: manifest.id, ...body }) })
    return { status: r.status, ...(JSON.parse(r.text || '{}') as { id: number; error?: string; state: { version: number; asks: Ask[]; changes: { id: number }[] } }) }
  }
  const start = (text: string, more: object = {}) => api('ask', { text, route: '/', marks: [mark('routes/index.tsx', 1)], seen: [mark('routes/index.tsx', 0), mark('job-row.tsx', 2)], ...more })
  const ask = async (text: string, more: object = {}): Promise<Ask> => {
    const { id, error } = await start(text, more)
    assert.ok(id, error)
    for (;;) {
      const a = (await api('state')).state.asks.find((x) => x.id === id)!
      if (a.step !== 'working') return a
      await new Promise((ok) => setTimeout(ok, 100))
    }
  }
  const words = async (from: string, to: string) => {
    const { state } = await api('state')
    const { texts } = (await api('inspect', { marks: [mark('routes/index.tsx', 0)], texts: [from] })) as unknown as { texts: { at: object }[] }
    return api('change', { edit: { kind: 'words', at: texts[0]!.at, from, to }, route: '/', version: state.version })
  }
  return { email, gate, app, api, start, ask, words }
}

test('the agent hears the request and what the source says, never what the page shows', async () => {
  const e = await editor()
  const a = await e.ask('tell me the brief', { marks: [mark('job-row.tsx', 2)], texts: ['Ines Okafor'], page: 'Ines Okafor 555-0142' })
  assert.match(a.note, /tell me the brief/)
  assert.match(a.note, /pointed at <p> at examples\/workshop\/apps\/web\/src\/features\/job-row\.tsx:\d+/)
  assert.match(a.note, /<h1> at .*index\.tsx:\d+ with the words \["Todays jobs"\]/)
  assert.doesNotMatch(a.note, /Ines|555|Touring|a\d+@example/)
})

test('a change is built and waits for the person to look', async () => {
  const e = await editor()
  const a = await e.ask('show how late')
  assert.deepEqual([a.step, a.files, a.note], ['ready', 1, 'Late bikes now say to call the customer.'])
  // Not in the list, so not sent, until they say so.
  assert.doesNotMatch((await send(`${w.gate}/send`, { headers: { accept: 'text/html', cookie: e.gate } })).text, /show how late/)
  assert.equal((await e.ask('add a file')).step, 'ready')
  const b = await e.ask('break it first')
  assert.deepEqual([b.step, b.note], ['ready', 'Done, after 2 tries.'])
})

test('anything outside the app’s own code is refused, and nothing of it is kept', async () => {
  const e = await editor()
  for (const [text, why] of [['change the settings', /vite\.config\.ts/], ['add a package', /package\.json/], ['link out', /people\.ts/], ['never works', /didn't work/], ['nothing to do', /a developer should do it/]] as const) {
    const a = await e.ask(text)
    assert.deepEqual([a.step, a.files], ['failed', 0], text)
    assert.match(a.note, why)
    assert.equal((await e.api('accept', { id: a.id })).status, 409)
    assert.equal((await send(`${w.app}/__live/look/${a.id}`, { headers: { cookie: e.app } })).status, 404)
  }
})

test('it may change files and nothing else', async () => {
  const a = await (await editor()).ask('run things')
  assert.equal(a.note, 'execute: no, fetch: no, other: no, switch_mode: no, read: yes, delete: yes')
})

test('it can’t get out of its folder', { skip: !confines && !process.env.CI && 'this kernel can’t confine programs' }, async () => {
  assert.ok(confines, 'the machine that runs these for real has to confine programs')
  const got = JSON.parse((await (await editor()).ask('get out')).note) as Record<string, string>
  assert.equal(got['write here'], 'worked')
  assert.equal(got.secrets, 'none')
  const rest = Object.entries(got).filter(([k]) => k !== 'write here' && k !== 'secrets')
  assert.equal(rest.length, 9)
  for (const [k, v] of rest) assert.match(v, /^refused \((EACCES|EPERM)\)$/, k)
  assert.deepEqual(w.outside, [])
})

test('nothing it starts outlives it, and it can’t use up the machine', { skip: !confines && !process.env.CI && 'this kernel can’t confine programs' }, async () => {
  const e = await editor()
  const left = await e.ask('stay behind')
  assert.equal(left.note, 'Left something running.')
  const homes = join(w.data, 'ask/home')
  const ticks = () => readdirSync(homes).map((h) => join(homes, h, 'ticks')).filter((f) => existsSync(f)).map((f) => statSync(f).size)
  const before = ticks()
  assert.equal(before.length, 1)
  await new Promise((ok) => setTimeout(ok, 500))
  assert.deepEqual(ticks(), before)
  for (const text of ['eat the memory', 'start hundreds']) {
    const a = await e.ask(text)
    assert.deepEqual([a.step, /more of the machine/.test(a.note)], ['failed', true], `${text}: ${a.note}`)
  }
  assert.equal(spawnSync('pgrep', ['-f', '^sleep 60$']).status, 1)
  assert.equal((await e.ask('show how late')).step, 'ready')
})

test('with a port to its model open, the rest stays shut', { skip: !confines && !process.env.CI && 'this kernel can’t confine programs' }, async () => {
  const listen = async () => {
    const s = net.createServer((c) => c.end())
    await new Promise<void>((ok) => s.listen(0, '127.0.0.1', ok))
    return { port: (s.address() as net.AddressInfo).port, close: () => s.close() }
  }
  const [model, database] = [await listen(), await listen()]
  // Python, because Node can't ask for the odd kinds of socket.
  const script = `
import socket, sys
def t(name, f):
    try: f(); print(name, 'worked')
    except OSError as e: print(name, 'refused')
def go(port, *kind):
    s = socket.socket(*kind); s.settimeout(2); s.connect(('127.0.0.1', port))
I, S = socket.AF_INET, socket.SOCK_STREAM
t('model', lambda: go(${model.port}, I, S))
t('names', lambda: socket.getaddrinfo('localhost', 80))
t('udp', lambda: socket.socket(I, socket.SOCK_DGRAM))
t('database', lambda: go(${database.port}, I, S))
t('multipath', lambda: go(${database.port}, I, S, 262))
t('sctp', lambda: go(${database.port}, I, socket.SOCK_SEQPACKET))
t('raw', lambda: socket.socket(I, socket.SOCK_RAW, 1))
t('file', lambda: socket.socket(socket.AF_UNIX, S).connect('${join(w.data, '../socket')}'))
`
  const out = await new Promise<string>((ok) => execFile(gateBinary, ['confined', '--port', String(model.port), '--', 'python3', '-S', '-c', script], (_, a, b) => ok(a + b)))
  assert.deepEqual(out.trim().split('\n'), ['model worked', 'names worked', 'udp refused', 'database refused', 'multipath refused', 'sctp refused', 'raw refused', 'file refused'])
  for (const s of [model, database]) s.close()
})

test('one at a time, it can be stopped, and stopping leaves nothing', async () => {
  const e = await editor()
  const { id } = await e.start('take your time')
  await new Promise((ok) => setTimeout(ok, 600))
  assert.match((await e.start('show how late')).error!, /One request at a time/)
  assert.deepEqual((await e.api('drop', { id })).state.asks, [])
  const jobs = join(w.data, 'ask/jobs')
  for (let i = 0; i < 50 && readdirSync(jobs).length; i++) await new Promise((ok) => setTimeout(ok, 100))
  assert.deepEqual(readdirSync(jobs), [])
  assert.equal((await e.ask('show how late')).step, 'ready')
  for (const text of ['', '   ', 'x'.repeat(2001)]) assert.ok((await e.start(text)).error)
})

test('someone taken off the list stops their agent, and their previews close', async () => {
  const e = await editor()
  const a = await e.ask('show how late')
  const look = await send(`${w.app}/__live/look/${a.id}`, { headers: { cookie: e.app } })
  const other = await editor()
  assert.equal((await send(`${w.app}/__live/look/${a.id}`, { headers: { cookie: other.app } })).status, 404)
  await e.start('take your time')
  w.cli('remove', '--data', w.data, e.email)
  w.invite(e.email, 'Ana')
  const back = await send(`${w.app}${look.headers.location}`, { headers: { cookie: other.app, accept: 'text/html' } })
  assert.doesNotMatch(back.text, /iframe/)
  const jobs = join(w.data, 'ask/jobs')
  for (let i = 0; i < 50 && readdirSync(jobs).length; i++) await new Promise((ok) => setTimeout(ok, 100))
  assert.deepEqual(readdirSync(jobs), [])
})

test('kept requests go with the next Send, on top of words changed before and after, one commit each', async () => {
  const e = await editor()
  await e.words('Todays jobs', "Today's jobs")
  const a = await e.ask('add a file')
  assert.equal((await e.api('accept', { id: a.id })).status, 200)
  await e.words("Today's jobs", 'Jobs for today')
  // A developer changes another part of the same file in the meantime.
  w.develop('examples/workshop/apps/web/src/routes/index.tsx', (t) => t.replace('Something went wrong. Try again.', 'Something went wrong. Try that again.'))
  const page = await send(`${w.gate}/send`, { headers: { accept: 'text/html', cookie: e.gate } })
  assert.match(page.text, /You asked an AI<\/span><ins>add a file/)
  const f = Object.fromEntries([...page.text.matchAll(/name="(token|version)" value="([^"]*)"/g)].map((m) => [m[1], m[2]]))
  const picks = [...page.text.matchAll(/name="pick" value="(\d+)"/g)].map((m) => `pick=${m[1]}`).join('&')
  const from = w.pulls.length
  const done = await send(`${w.gate}/send`, { method: 'POST', headers: { ...FORM, origin: w.gate, cookie: e.gate }, body: `${picks}&token=${f.token}&version=${f.version}` })
  assert.match(done.text, /<h1>Sent/, done.text)
  assert.equal(w.pulls.length, from + 1)
  const pr = w.pulls.at(-1)!
  assert.match(pr.title, /some written by an AI/)
  assert.match(pr.body, /\*\*an AI agent wrote the code\*\*/)
  assert.match(pr.body, /New file `examples\/workshop\/apps\/web\/src\/features\/hello\.tsx`/)
  assert.deepEqual(w.git('log', '--format=%s', `main..${pr.head}`).split('\n'), ['add a file', 'Change “Todays jobs” to “Jobs for today”'])
  const text = w.git('show', `${pr.head}:examples/workshop/apps/web/src/routes/index.tsx`)
  for (const part of ['Jobs for today', '<Hello />', 'Try that again.']) assert.ok(text.includes(part), part)
  // The check a pipeline runs never lets this through as words and looks.
  assert.equal(w.cli('check', '--repo', w.remote, 'main', pr.head).code, 2)
  const { state } = await e.api('state')
  assert.ok(state.asks.every((x) => x.sent))
})

test('a request that no longer fits is flagged, not forced', async () => {
  const e = await editor()
  const a = await e.ask('add a file')
  await e.api('accept', { id: a.id })
  w.develop('examples/workshop/apps/web/src/routes/index.tsx', (t) => t.replace("import { JobRow } from '../features/job-row.tsx'", "import { JobRow } from '../features/job-row.tsx' // moved"))
  const page = await send(`${w.gate}/send`, { headers: { accept: 'text/html', cookie: e.gate } })
  const f = Object.fromEntries([...page.text.matchAll(/name="(token|version)" value="([^"]*)"/g)].map((m) => [m[1], m[2]]))
  const from = w.pulls.length
  const done = await send(`${w.gate}/send`, { method: 'POST', headers: { ...FORM, origin: w.gate, cookie: e.gate }, body: `pick=${a.id}&token=${f.token}&version=${f.version}` })
  assert.match(done.text, /no longer fits/)
  assert.equal(w.pulls.length, from)
  assert.ok(existsSync(w.data))
})
