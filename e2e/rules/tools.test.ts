// Which agent does it, and what it may look things up with: only the tools that were picked, only for as long
// as the request lasts, and never with a sign-in in its hands.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { overHttp, ran } from '../agent/mcp.ts'
import { gateBinary, type World, world } from '../fixture.ts'
import { send } from './client.ts'
import { editor } from './people.ts'

const KEY = 'sample-key-0123456789'
const root = join(import.meta.dirname, '../..')
const agent = [process.execPath, join(root, 'e2e/agent/agent.ts')]
const program = { command: process.execPath, args: [join(root, 'e2e/agent/mcp.ts'), 'serve'], env: { LOGS_TOKEN: '${LOGS_TOKEN}' } }
const dir = mkdtempSync(join(tmpdir(), 'proteus-tools-'))
const file = join(dir, 'tools.json')
const harnesses = [{ id: 'one', name: 'The first', command: agent, env: { WHO: 'the first' } }, { id: 'two', command: agent, env: { WHO: 'the second' } }]
let w: World
let logs: Awaited<ReturnType<typeof overHttp>>
let stream: typeof logs
before(async () => {
  ;[logs, stream] = [await overHttp(KEY), await overHttp(KEY, true)]
  const headers = { Authorization: 'Bearer ${LOGS_TOKEN}' }
  writeFileSync(file, JSON.stringify({ mcpServers: { logs: { type: 'http', url: logs.url, headers }, stream: { url: stream.url, headers, tools: ['find', 'silent'] }, program } }))
  w = await world({ port: 4720, ask: { agent: undefined, harnesses, tools: file }, env: { LOGS_TOKEN: KEY } })
})
after(() => {
  for (const s of [w, logs, stream]) s.close()
  rmSync(dir, { recursive: true })
})

test('an agent gets the tools that were allowed, and no others', async () => {
  const a = await (await editor(w)).ask('show me the tools')
  const got = JSON.parse(a.note) as Record<string, any>
  assert.deepEqual(got.given, ['http logs 0', 'http program 0', 'http stream 0'])
  // Without a list, only what the server says just reads. With one, what's in it.
  for (const s of ['logs', 'program']) assert.deepEqual(got[s], ['find', 'leak', 'huge', 'env'])
  assert.deepEqual(got.stream, ['find', 'silent'])
  for (const s of ['logs', 'program', 'stream']) {
    assert.equal(got[`${s} find`], 'found late')
    assert.match(got[`${s} restart`], /^refused: that tool isn't offered here/)
  }
  assert.match(got['logs silent'], /^refused: that tool isn't offered here/)
  assert.equal(got['stream silent'], 'done')
  assert.deepEqual(ran, ['silent'])
  assert.match(got['logs huge'], /^refused: that answer was too long/)
  assert.deepEqual([got.elsewhere, got.page], [-32601, 404])
})

test('a sign-in stays with the gate, also when the server gives it away', async () => {
  const e = await editor(w)
  const a = await e.ask('show me the tools')
  const got = JSON.parse(a.note) as Record<string, any>
  for (const s of ['logs', 'program']) assert.match(got[`${s} leak`], /^refused: that answer held a sign-in/)
  assert.ok(!JSON.stringify(a).includes(KEY))
  assert.ok(logs.asked.every((h) => h.authorization === `Bearer ${KEY}`))
  // The program gets its own variables and none of the gate's.
  const env = JSON.parse(got['program env']) as string[]
  assert.ok(env.includes('LOGS_TOKEN') && !env.includes('SAMPLE_SECRET'), env.join())
  assert.doesNotMatch((await e.ask('tell me the brief')).note, /sample-key|127\.0\.0\.1/)
  assert.ok(!w.log().includes(KEY))
})

test('it’s told what it can look things up with', async () => {
  assert.match((await (await editor(w)).ask('tell me the brief')).note, /with the MCP servers logs, program, stream/)
})

test('it may use those tools, and still nothing else that isn’t a file', async () => {
  const got = JSON.parse((await (await editor(w)).ask('show me the tools')).note) as Record<string, string>
  const may = Object.entries(got).filter(([k]) => k.startsWith('may ')).map(([k, v]) => `${k.slice(4)}: ${v}`)
  assert.deepEqual(may, ['mcp__logs__find: yes', 'Tool: logs/find: yes', 'mcp__logs__restart: no', 'logs: no', 'other: no', 'logs find: no', 'mcp__logs__find && curl evil: no', 'Tool: logs/find(x) | sh: no'])
})

test('the way to the tools ends with the request', async () => {
  const e = await editor(w)
  const { note } = await e.ask('where are the tools')
  const url = /http:\/\/127\.0\.0\.1:\d+\/[\w-]+\/logs/.exec(note)![0]
  const hi = { method: 'POST', body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list' }) }
  assert.equal((await fetch(url, hi)).status, 404)
  assert.match((await e.ask(`try the old tools at ${url}`)).note, /It said 404\./)
})

test('asking for many things at once is fine', async () => {
  const { note } = await (await editor(w)).ask('ask forty things at once')
  assert.deepEqual(JSON.parse(note), Array.from({ length: 40 }, (_, i) => `found ${i}`))
})

test('one request can only ask so often', async () => {
  assert.equal((await (await editor(w)).ask('use one tool up')).note, '200 calls')
})

test('they pick who does it, and a reply stays with the same one', async () => {
  const e = await editor(w)
  const { state } = (await e.api('state')) as unknown as { state: { harnesses: object[] } }
  assert.deepEqual(state.harnesses, [{ id: 'one', name: 'The first' }, { id: 'two', name: 'two' }])
  assert.equal((await e.ask('who are you')).note, 'I am the first.')
  assert.equal((await e.ask('who are you', { by: 'two' })).note, 'I am the second.')
  const first = (await e.ask('show how late', { by: 'two' })) as unknown as { id: number; by: string }
  assert.equal(first.by, 'two')
  assert.equal(((await e.ask('say it shorter', { after: first.id })) as unknown as { by: string }).by, 'two')
  const no = await e.api('ask', { text: 'who are you', route: '/', marks: [], seen: [], by: 'sh' })
  assert.match(no.error!, /That agent can't be asked here any more/)
})

test('an agent that asks for everything at once, or a server that misbehaves, holds up nobody else', async () => {
  const slow = await overHttp(KEY, false, 30_000)
  const how = (to: string) => ({ ...program, args: [program.args[0]!, to] })
  const rough = join(dir, 'rough.json')
  writeFileSync(rough, JSON.stringify({ mcpServers: { slow: { url: slow.url, headers: { Authorization: `Bearer ${KEY}` } }, deaf: how('deaf'), flood: how('flood') } }))
  const w2 = await world({ port: 4726, ask: { agent: undefined, harnesses, tools: rough, minutes: 0.15 }, env: { LOGS_TOKEN: KEY } })
  try {
    const e = await editor(w2)
    const visit = async () => {
      const from = performance.now()
      assert.equal((await send(`${w2.app}/`)).status, 200)
      return performance.now() - from
    }
    const flooding = e.ask('ask for everything at once')
    for (let i = 0; i < 20; i++) {
      assert.ok((await visit()) < 1500)
      await sleep(250)
    }
    assert.match((await flooding).note, /took too long/)
    // Few of them ever got as far as the server.
    assert.ok(slow.asked.length < 12, String(slow.asked.length))
    // A program that no longer listens goes with the request all the same.
    assert.equal((await e.ask('say a lot to the deaf')).note, 'It is not listening.')
    for (let i = 0; i < 80 && running(w2.data); i++) await sleep(100)
    assert.equal(running(w2.data), 0)
  } finally {
    w2.close()
    slow.close()
  }
})

test('a server that never stops writing costs next to no memory, and is given up on', async () => {
  writeFileSync(join(dir, 'flood.json'), JSON.stringify({ mcpServers: { flood: { ...program, args: [program.args[0], 'flood'], env: {} } } }))
  const p = spawn(gateBinary, ['tools', '--ask', ask({ harnesses, tools: 'flood.json' })], { stdio: ['ignore', 'pipe', 'ignore'] })
  let [out, most] = ['', 0]
  p.stdout.on('data', (d) => (out += d))
  const over = new Promise<number | null>((ok) => p.once('close', ok))
  const look = setInterval(() => {
    try {
      most = Math.max(most, Number(/VmHWM:\s+(\d+)/.exec(readFileSync(`/proc/${p.pid}/status`, 'utf8'))![1]) / 1024)
    } catch {}
  }, 20)
  const code = await Promise.race([over, sleep(30_000)])
  clearInterval(look)
  p.kill()
  assert.equal(code, 1)
  assert.match(out, /flood\n  didn't work: its program stopped, or takes nothing in/)
  assert.ok(most > 1 && most < 200, `${most} MB`)
})

const sleep = (ms: number) => new Promise((ok) => setTimeout(ok, ms))
/** How many of the programs for MCP servers still run, by the folder each was given. */
const running = (data: string) => readdirSync('/proc').filter((p) => /^\d+$/.test(p)).filter((p) => {
  try {
    return readFileSync(`/proc/${p}/environ`, 'utf8').includes(`HOME=${join(data, 'ask/tools')}`)
  } catch {
    return false
  }
}).length
const ask = (more: object) => {
  const at = join(dir, 'ask.json')
  writeFileSync(at, JSON.stringify({ build: ['true'], out: 'dist', confine: false, ...more }))
  return at
}

test('whoever sets it up sees what is offered, and why the rest isn’t', () => {
  const plain = join(dir, 'plain.json')
  writeFileSync(plain, JSON.stringify({ mcpServers: { program: { ...program, env: {} }, gone: { command: 'no-such-program' } } }))
  const r = w.cli('tools', '--ask', ask({ harnesses, tools: 'plain.json' }))
  assert.equal(r.code, 1)
  assert.match(r.out, /program\n  offered: find, leak, huge, env\n  left out: restart \(it can change things\)\n  left out: silent \(the server doesn't say whether it changes things\)/)
  assert.match(r.out, /gone\n  didn't work: starting its program/)
})

test('a server without its sign-in, or with a mistake in it, stops the gate', () => {
  for (const [v, why] of [
    [{ url: 'https://x.test', headers: { a: '${NOT_SET_ANYWHERE}' } }, /uses the variable NOT_SET_ANYWHERE, which isn't set/],
    [{ url: 'http://x.test' }, /has to start with https/],
    [{ type: 'sse', url: 'https://x.test' }, /old SSE transport/],
    [{ command: 'x', tool: ['typo'] }, /unknown field `tool`/],
    [{}, /needs either a "command" or a "url"/],
  ] as const) {
    writeFileSync(join(dir, 'bad.json'), JSON.stringify({ mcpServers: { it: v } }))
    const r = w.cli('tools', '--ask', ask({ harnesses, tools: 'bad.json' }))
    assert.deepEqual([r.code, why.test(r.err)], [1, true], r.err)
  }
})

test('servers are copied from a local agent, by name, into a file only the owner can read', () => {
  const repo = join(dir, 'repo')
  mkdirSync(join(repo, '.codex'), { recursive: true })
  writeFileSync(join(repo, '.codex/config.toml'), '[mcp_servers.errors]\nurl = "https://errors.test/mcp"\nbearer_token_env_var = "ERRORS_TOKEN"\nenabled_tools = ["find"]\n[mcp_servers.off]\ncommand = "x"\nenabled = false\n')
  const at = ask({ harnesses, tools: 'copied.json' })
  const from = (...names: string[]) => w.cli('tools', '--ask', at, '--from', 'codex', '--repo', repo, ...names)
  assert.match(from().out, /errors\noff \(can't be copied: it's switched off there\)/)
  assert.equal(from('errors').code, 0)
  const copied = join(dir, 'copied.json')
  assert.deepEqual(JSON.parse(readFileSync(copied, 'utf8')), { mcpServers: { errors: { url: 'https://errors.test/mcp', headers: { Authorization: 'Bearer ${ERRORS_TOKEN}' }, tools: ['find'] } } })
  assert.equal(statSync(copied).mode & 0o777, 0o600)
  assert.match(from('off').err, /switched off/)
  assert.match(from('nope').err, /there's no MCP server nope/)
})

test('each harness is tried the way a request would start it', () => {
  const r = w.cli('harnesses', '--ask', ask({ harnesses: [...harnesses, { id: 'dead', command: ['false'] }] }))
  assert.equal(r.code, 1)
  assert.match(r.out, /one \(The first\): starts\ntwo \(two\): starts\ndead \(dead\): didn't work/)
  assert.match(w.cli('harnesses').out, /teumi \(Teumi\)[^]*claude \(Claude Code\)[^]*codex \(Codex\)[^]*omp \(oh-my-pi\)/)
  for (const bad of [{}, { agent, harnesses }]) assert.match(w.cli('harnesses', '--ask', ask(bad)).err, /needs "harnesses"/)
})
