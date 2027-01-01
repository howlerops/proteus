// Asking an agent for a change, over plain HTTP: what it is told, what it may touch, and what is kept.
import assert from 'node:assert/strict'
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { execFile, spawnSync } from 'node:child_process'
import net from 'node:net'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { confines, gateBinary, type World, world } from '../fixture.ts'
import { send, signIn } from './client.ts'
import { look } from './people.ts'

const FORM = { 'content-type': 'application/x-www-form-urlencoded' }
const manifest = JSON.parse(readFileSync(join(import.meta.dirname, '../../examples/workshop/apps/web/dist-live-edit.manifest.json'), 'utf8')) as { id: string; files: string[] }
const mark = (file: string, n: number) => `${manifest.files.findIndex((f) => f.endsWith(file))}.${n}`
interface Ask { id: number; text: string; step: string; note: string; files: number; sent: string | null; seen: boolean; replies: string[]; after: number | null }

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

test('a reply goes on from the last result, and takes its place once it’s ready', async () => {
  const e = await editor()
  const asks = async () => (await e.api('state')).state.asks.map((x) => [x.id, x.step, x.text, x.replies, x.seen])
  await e.words('Todays jobs', "Today's jobs")
  const a = await e.ask('show how late')
  await look(w, e, a.id)
  await e.api('accept', { id: a.id })
  // One that fails, or does nothing, leaves the last result where it was.
  for (const [text, why] of [['and ruin it', /couldn't get this to work/], ['leave it alone', /fine as it is/]] as const) {
    const no = await e.ask(text, { after: a.id })
    assert.deepEqual([no.step, no.files, no.after], ['failed', 0, a.id], text)
    assert.match(no.note, why)
    await e.api('drop', { id: no.id })
  }
  assert.deepEqual(await asks(), [[a.id, 'kept', 'show how late', [], true]])
  const b = await e.ask('say it shorter', { after: a.id, route: '/customers' })
  assert.deepEqual([b.step, b.files, b.note], ['ready', 1, 'It now only says to call.'])
  // It's a new result, so they have to look again. The old one can't be opened, kept or replied to.
  assert.deepEqual(await asks(), [[b.id, 'ready', 'show how late', ['say it shorter'], false]])
  assert.equal((await send(`${w.app}/__live/look/${a.id}`, { headers: { cookie: e.app } })).status, 404)
  for (const after of [a.id, 99]) assert.match((await e.start('say it shorter', { after })).error!, /isn't in your list any more/)
  assert.match((await e.api('accept', { id: b.id })).error!, /Look at it first/)
  // The agent hears what was said before, what it's replying to, and nothing the page shows.
  const c = await e.ask('read me all of it', { after: b.id })
  for (const part of [/asked for first[^]*show how late[^]*first result:[^]*say it shorter[^]*different:[^]*read me all of it/, /- examples\/workshop\/apps\/web\/src\/features\/job-row\.tsx/]) assert.match(c.note, part)
  assert.doesNotMatch(c.note, /Ines|a\d+@example/)
  // Someone else's result is no use to anyone.
  const other = await editor()
  assert.ok((await other.start('say it shorter', { after: b.id })).error)
  await look(w, e, b.id)
  assert.equal((await e.api('accept', { id: b.id })).status, 200)
  const page = await send(`${w.gate}/send`, { headers: { accept: 'text/html', cookie: e.gate } })
  assert.match(page.text, /show how late<\/ins>.*Then: say it shorter/)
  const f = Object.fromEntries([...page.text.matchAll(/name="(token|version)" value="([^"]*)"/g)].map((m) => [m[1], m[2]]))
  await send(`${w.gate}/send`, { method: 'POST', headers: { ...FORM, origin: w.gate, cookie: e.gate }, body: `pick=${b.id}&token=${f.token}&version=${f.version}` })
  const pr = w.pulls.at(-1)!
  assert.match(pr.body, /`show how late`, then `say it shorter`\. They looked at the result/)
  // One commit, with the whole of it.
  assert.deepEqual(w.git('log', '--format=%s', `main..${pr.head}`).split('\n'), ['show how late'])
  const text = w.git('show', `${pr.head}:examples/workshop/apps/web/src/features/job-row.tsx`)
  assert.ok(text.includes('(call)') && !text.includes('(call them)'))
})

test('a reply can undo the whole of it, and the limits hold for both together', async () => {
  const e = await editor()
  const a = await e.ask('show how late')
  const none = await e.ask('put it back', { after: a.id })
  assert.deepEqual([none.step, none.note], ['failed', 'It is as it was.'])
  const b = await e.ask('change the settings', { after: a.id })
  assert.deepEqual([b.step, b.files], ['failed', 0])
  assert.match(b.note, /needs a developer/)
  const forty = await e.ask('forty files')
  const more = await e.ask('add a file', { after: forty.id })
  assert.deepEqual([more.step, more.note], ['failed', 'That was too big for one go. Ask for a smaller part.'])
})

test('anything outside the app’s own code is refused, and nothing of it is kept', async () => {
  const e = await editor()
  // They hear it in plain words, and the log has the rest.
  const dev = /^This one needs a developer\. Nothing changed\.$/
  for (const [text, why, log] of [['change the settings', dev, /only developers may change \S+vite\.config\.ts/], ['add a package', dev, /only developers may change \S+package\.json/], ['link out', dev, /only developers may change \S+people\.ts/], ['never works', /^The AI couldn't get this to work\. Nothing changed\. Ask a developer/, /the app didn't build:\n[^]*\n {2}\| .*index\.tsx/], ['nothing to do', /a developer should do it/, /failed: That needs a new kind of record/]] as const) {
    const a = await e.ask(text)
    assert.deepEqual([a.step, a.files], ['failed', 0], text)
    assert.match(a.note, why)
    assert.doesNotMatch(a.note, /\/|\.tsx?/)
    assert.match(w.log(), log)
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
  assert.equal(rest.length, 11)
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
    assert.deepEqual([a.step, a.note], ['failed', 'That was too big for one go. Ask for a smaller part.'], `${text}: ${a.note}`)
  }
  assert.match(w.log(), /used more of the machine than one request may/)
  assert.equal(spawnSync('pgrep', ['-f', '^sleep 60$']).status, 1)
  assert.equal((await e.ask('show how late')).step, 'ready')
})

test('memory that programs share, or that belongs to none of them, counts too', { skip: !confines && !process.env.CI && 'this kernel can’t confine programs' }, async () => {
  const run = (script: string) => new Promise<{ code: number; out: string }>((ok) => {
    const p = execFile(gateBinary, ['confined', '--megabytes', '300', '--', 'python3', '-S', '-c', script], { timeout: 20_000 }, (_, a, b) => ok({ code: p.exitCode ?? -1, out: a + b }))
  })
  const shared = (mb: number) => `
import mmap, time
m = mmap.mmap(-1, ${mb} << 20)
for o in range(0, ${mb} << 20, 4096): m[o] = 1
time.sleep(${mb > 300 ? 10 : 0.5})
print('done')`
  assert.deepEqual(await run(shared(200)), { code: 0, out: 'done\n' })
  const over = await run(shared(500))
  assert.equal(over.code, 97)
  assert.match(over.out, /stopped a request: \d+ programs, \d+ MB/)
  const odd = await run(`
import ctypes, os
libc = ctypes.CDLL(None, use_errno=True)
for name, go in [('memfd', lambda: libc.memfd_create(b'x', 0)), ('secret', lambda: libc.syscall(447, 0)), ('shmget', lambda: libc.shmget(0, 4096, 0o1600))]:
    ctypes.set_errno(0); print(name, go(), ctypes.get_errno())`)
  assert.equal(odd.out, 'memfd -1 13\nsecret -1 13\nshmget -1 13\n')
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
import ctypes, socket, sys
def t(name, f):
    # 13 is what the limits answer. Another number means it failed for a reason of its own.
    try: f(); print(name, 'worked')
    except OSError as e: print(name, 'refused' if e.errno == 13 else 'failed %s' % e.errno)
libc = ctypes.CDLL(None, use_errno=True)
def ring():
    if libc.syscall(425, 1, ctypes.create_string_buffer(120)) < 0: raise OSError(ctypes.get_errno(), 'io_uring')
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
t('ring', ring)
t('file', lambda: socket.socket(socket.AF_UNIX, S).connect('${join(w.data, '../socket')}'))
`
  const go = (file: string, args: string[]) => new Promise<string[]>((ok) => execFile(file, args, (_, a, b) => ok((a + b).trim().split('\n'))))
  const python = ['python3', '-S', '-c', script]
  assert.deepEqual(await go(gateBinary, ['confined', '--port', String(model.port), '--', ...python]), ['model worked', 'names worked', 'udp refused', 'database refused', 'multipath refused', 'sctp refused', 'raw refused', 'ring refused', 'file refused'])
  // With no limits, none of them is refused that way. Some may not exist on this machine at all.
  const free = await go(python[0]!, python.slice(1))
  assert.deepEqual(free.filter((l) => / refused$/.test(l)), [])
  for (const must of ['udp', 'database', 'file']) assert.ok(free.includes(`${must} worked`), free.join())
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
  const CHROME = { accept: 'text/html', 'sec-ch-ua': '"Chromium";v="152"' }
  const e = await editor()
  const a = await e.ask('show how late')
  const look = () => send(`${w.app}/__live/look/${a.id}`, { headers: { cookie: e.app } })
  const { location } = (await look()).headers
  // Looking again leaves nothing more behind.
  const records = readdirSync(join(w.data, 'previews')).length
  for (let i = 0; i < 3; i++) assert.equal((await look()).headers.location, location)
  assert.equal(readdirSync(join(w.data, 'previews')).length, records)
  const open = (cookie: string) => send(`${w.app}${location}`, { headers: { ...CHROME, cookie } })
  assert.match((await open(e.app)).text, /<iframe/)
  const other = await editor()
  assert.equal((await send(`${w.app}/__live/look/${a.id}`, { headers: { cookie: other.app } })).status, 404)
  assert.equal((await open(other.app)).status, 404)
  await e.start('take your time')
  w.cli('remove', '--data', w.data, e.email)
  // Back on the list, with a session of their own that works. The old preview still doesn't open.
  const back = await signIn(send, w, w.invite(e.email, 'Ana'))
  assert.equal((await send(`${w.app}/`, { headers: { ...CHROME, cookie: back.app } })).headers['cache-control'], 'private, no-store')
  assert.equal((await open(back.app)).status, 404)
  const jobs = join(w.data, 'ask/jobs')
  for (let i = 0; i < 50 && readdirSync(jobs).length; i++) await new Promise((ok) => setTimeout(ok, 100))
  assert.deepEqual(readdirSync(jobs), [])
})

test('kept requests go with the next Send, on top of words changed before and after, one commit each', async () => {
  const e = await editor()
  await e.words('Todays jobs', "Today's jobs")
  const a = await e.ask('add a file')
  await look(w, e, a.id)
  assert.equal((await e.api('accept', { id: a.id })).status, 200)
  await e.words("Today's jobs", 'Jobs for today')
  // A developer changes another part of the same file in the meantime.
  w.develop('examples/workshop/apps/web/src/routes/index.tsx', (t) => t.replace('Something went wrong. Try again.', 'Something went wrong. Try that again.'))
  const page = await send(`${w.gate}/send`, { headers: { accept: 'text/html', cookie: e.gate } })
  assert.match(page.text, /You asked an AI<\/span> <ins>add a file/)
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
  await look(w, e, a.id)
  assert.equal((await e.api('accept', { id: a.id })).status, 200)
  w.develop('examples/workshop/apps/web/src/routes/index.tsx', (t) => t.replace("import { JobRow } from '../features/job-row.tsx'", "import { JobRow } from '../features/job-row.tsx' // moved"))
  const page = await send(`${w.gate}/send`, { headers: { accept: 'text/html', cookie: e.gate } })
  const f = Object.fromEntries([...page.text.matchAll(/name="(token|version)" value="([^"]*)"/g)].map((m) => [m[1], m[2]]))
  const from = w.pulls.length
  const done = await send(`${w.gate}/send`, { method: 'POST', headers: { ...FORM, origin: w.gate, cookie: e.gate }, body: `pick=${a.id}&token=${f.token}&version=${f.version}` })
  assert.match(done.text, /no longer fits/)
  assert.equal(w.pulls.length, from)
  assert.ok(existsSync(w.data))
})
