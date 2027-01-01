// What can be found wrong before anyone opens a page is said before anyone does.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import net from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { brotliCompressSync, deflateSync, gzipSync } from 'node:zlib'
import { gateBinary } from '../fixture.ts'
import { send, signIn } from './client.ts'
import { INDEX, manifest, PAGE, web } from './people.ts'

const root = join(import.meta.dirname, '../..')
const built = join(web, 'dist-live-edit')
const env = { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_SYSTEM: '/dev/null' }
const tmp = mkdtempSync(join(tmpdir(), 'proteus-start-'))
const repo = join(tmp, 'app')
const editor = join(tmp, 'dist-live-edit')
const git = (...args: string[]) => execFileSync('git', ['-c', 'user.name=Dev', '-c', 'user.email=dev@example.com', ...args], { cwd: repo, encoding: 'utf8', env }).trim()

const args = (more: Record<string, string> = {}) =>
  ['local', ...Object.entries({ repo, editor, overlay: join(root, 'packages/overlay/dist/overlay.js'), data: join(tmp, 'data'), port: '4756', ...more }).flatMap(([k, v]) => (v ? [`--${k}`, v] : [`--${k}`]))]
/** Starts it, and gives everything it said once it's up or has stopped. */
async function start(more: Record<string, string> = {}, cwd = tmp) {
  const p = spawn(gateBinary, args(more), { cwd, env })
  let [out, err] = ['', '']
  p.stdout.on('data', (d) => (out += d))
  p.stderr.on('data', (d) => (err += d))
  await new Promise<void>((ok) => (p.stdout.on('data', () => out.includes('minutes') && ok()), p.once('close', () => ok())))
  return { out, get err() { return err }, up: p.exitCode === null, stop: () => new Promise((ok) => (p.exitCode === null ? (p.once('close', ok), p.kill()) : ok(0))) }
}
async function refused(more: Record<string, string>, why: RegExp, cwd?: string) {
  const g = await start(more, cwd)
  await g.stop()
  assert.ok(!g.up, `it started with ${JSON.stringify(more)}`)
  assert.match(g.err, why)
  assert.equal(g.out, '', 'no link for a gate that isn’t there')
}
const copy = (name: string, change: (m: Record<string, unknown>) => object) => {
  const to = join(tmp, name)
  cpSync(built, to, { recursive: true })
  writeFileSync(`${to}.manifest.json`, JSON.stringify(change(JSON.parse(readFileSync(`${built}.manifest.json`, 'utf8')))))
  return to
}

before(() => {
  mkdirSync(repo)
  for (const f of manifest.files) cpSync(join(root, f), join(repo, f))
  git('init', '-q', '-b', 'main')
  git('add', '-A')
  git('commit', '-qm', 'App')
  copy('dist-live-edit', (m) => m)
})
after(() => rmSync(tmp, { recursive: true }))

test('a good setup starts, says nothing odd, and gives the link last', async () => {
  const g = await start()
  await g.stop()
  assert.match(g.out, /^Open http:\/\/127\.0\.0\.1:4756\/signin\?token=\S+\n.*15 minutes\.\n$/)
  assert.match(g.err, /^listening on 127\.0\.0\.1:4756\n$/)
})

test('a --repo that doesn’t hold the build’s source is refused, and the right folder named', async () => {
  const sub = join(repo, 'examples/workshop/apps/web')
  await refused({ repo: sub }, new RegExp(`isn't in --repo .*holds \\.git, which is ${repo.replaceAll('.', '\\.')}`))
  await refused({ repo: '.' }, /holds \.git, which is /, sub)
  const other = join(tmp, 'other')
  mkdirSync(other)
  await refused({ repo: other }, /isn't in --repo .*It has to be the repo that the editor build was made from/)
  await refused({ repo: join(tmp, 'typo') }, /there is no folder .*typo/)
  // The gate for a team reads commits, and says the same of one without the app in it.
  execFileSync('git', ['init', '-q', '-b', 'main', other], { env })
  execFileSync('git', ['-c', 'user.name=D', '-c', 'user.email=d@x', 'commit', '-q', '--allow-empty', '-m', 'x'], { cwd: other, env })
  const commit = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: other, encoding: 'utf8', env }).trim()
  const at = copy('elsewhere-live-edit', (m) => ({ ...m, commit, dirty: false }))
  const all = ['serve', '--repo', other, '--editor', at, '--overlay', join(root, 'packages/overlay/dist/overlay.js'), '--data', join(tmp, 'd2'), '--listen', '127.0.0.1:4757', '--app-origin', 'http://app.localhost:4757', '--gate-origin', 'http://gate.localhost:4757']
  assert.throws(() => execFileSync(gateBinary, all, { env, encoding: 'utf8', stdio: 'pipe', timeout: 10_000 }), /isn't in --repo/)
})

test('an error can be copied for an agent of one’s own, and that can be switched off', async () => {
  const [app, gate] = ['http://localhost:4756', 'http://127.0.0.1:4756']
  for (const on of [true, false]) {
    const g = await start(on ? {} : { 'no-errors': '' })
    const me = await signIn(send, { app, gate }, /http\S+/.exec(g.out)![0])
    const headers = { cookie: me.app, origin: app, 'content-type': 'application/json' }
    const api = async (op: string, more = {}) => JSON.parse((await send(`${app}/__live/api/${op}`, { method: 'POST', headers, body: JSON.stringify({ build: manifest.id, ...more }) })).text)
    assert.equal((await send(`${app}/__live/start.js?build=${manifest.id}`, { headers: { cookie: me.app } })).text.includes('__LER__'), on)
    assert.equal((await api('state')).state.errors, on)
    const said = await api('report', { route: '/', report: 'NOW: error: TypeError' })
    assert.match(on ? said.text : said.error, on ? /Find the cause in this repo/ : /Errors aren't recorded here/)
    await g.stop()
  }
})

test('code that changed since the build is said once, here and to the page', async () => {
  const file = join(repo, INDEX)
  const text = readFileSync(file, 'utf8')
  const state = async (link: string) => {
    const [app, gate] = ['http://localhost:4756', 'http://127.0.0.1:4756']
    const me = await signIn(send, { app, gate }, link)
    const r = await send(`${app}/__live/api/state`, { method: 'POST', headers: { cookie: me.app, origin: app, 'content-type': 'application/json' }, body: JSON.stringify({ build: manifest.id }) })
    assert.match((await send(`${app}/`, { headers: { ...PAGE, cookie: me.app } })).text, /__live/)
    return JSON.parse(r.text).state as { stale: boolean }
  }
  const same = await start()
  assert.equal((await state(/http\S+/.exec(same.out)![0])).stale, false)
  await same.stop()
  writeFileSync(file, text.replace('Todays jobs', "Today's jobs"))
  const g = await start()
  assert.ok(g.up)
  assert.equal(g.err.match(/has changed since this editor build was made/g)?.length, 1)
  assert.match(g.err, /PROTEUS_EDITOR_BUILD=yes vite build --mode live-edit/)
  assert.equal((await state(/http\S+/.exec(g.out)![0])).stale, true)
  await g.stop()
  writeFileSync(file, text)
})

test('an editor build that was replaced while it runs is said once, and a page from it isn’t told to reload', async () => {
  const at = copy('later-live-edit', (m) => m)
  const g = await start({ editor: at })
  const [app, gate] = ['http://localhost:4756', 'http://127.0.0.1:4756']
  const me = await signIn(send, { app, gate }, /http\S+/.exec(g.out)![0])
  const state = async (build: string) => send(`${app}/__live/api/state`, { method: 'POST', headers: { cookie: me.app, origin: app, 'content-type': 'application/json' }, body: JSON.stringify({ build }) })
  assert.match((await state('older')).text, /Reload the page/)
  copy('later-live-edit', (m) => ({ ...m, id: 'newer' }))
  for (let i = 0; i < 2; i++) assert.match((await state('newer')).text, /isn't ready for it yet/)
  assert.equal((await state(manifest.id)).status, 200, 'a page from before can carry on')
  // The new page would stay blank, so there's a plain one in its place. Nobody else is told a thing.
  const open = await send(`${app}/customers`, { headers: { ...PAGE, cookie: me.app } })
  assert.match(open.text, /The site was just updated.*Restart the gate.*<a href="\/customers">Try again/)
  assert.doesNotMatch(open.text, /<script/)
  assert.match(String(open.headers['cache-control']), /no-store/)
  const visitor = await send(`${app}/customers`, { headers: PAGE })
  assert.deepEqual([visitor.status, visitor.text], [404, ''])
  const file = readdirSync(join(at, 'assets')).find((f) => f.endsWith('.js'))!
  assert.equal((await send(`${app}/assets/${file}`, { headers: { cookie: me.app } })).status, 200, 'an open page still gets its files')
  await g.stop()
  const second = await start({ editor: at })
  await second.stop()
  assert.ok(second.up)
  assert.equal(g.err.match(/was replaced while the gate was running\. Restart the gate/g)?.length, 1)
})

test('everything else that is missing or misspelled', async () => {
  await refused({ editor: join(tmp, 'none') }, /none\.manifest\.json: it isn't there\. Make the editor build first/)
  await refused({ overlay: join(tmp, 'none.js') }, /reading the overlay, .*none\.js.*pnpm build/)
  for (const bad of ['/graphql=localhost:4000', '/graphql', 'graphql=http://localhost:4000', '/=http://localhost:4000', '/graphql=ftp://x', '/graphql=http://', '/__live/x=http://localhost:1']) await refused({ proxy: bad }, /isn't an address\. Write it as \/path=http:\/\/host:port/)
  const busy = net.createServer()
  await new Promise<void>((ok) => busy.listen(4756, '127.0.0.1', ok))
  await refused({}, /something else is using port 4756/)
  await new Promise((ok) => busy.close(ok))
})

test('a build that counts the page’s parts another way is refused', async () => {
  for (const [name, change] of [['newer', (m: object) => ({ ...m, scan: 3 })], ['older', (m: object) => ({ ...m, scan: 1 })], ['oldest', ({ scan: _, ...m }: Record<string, unknown>) => m]] as const)
    await refused({ editor: copy(`${name}-live-edit`, change) }, /count the parts of a page differently.*Update the plugin and the gate to the same version/)
})

test('rules that can’t be read stop it, in place of the usual ones', async () => {
  const file = join(repo, 'proteus.json')
  writeFileSync(file, '{"looks": [}')
  await refused({}, /proteus\.json/)
  rmSync(file)
})

const trace = (folder: string) => {
  try {
    return { code: 0, out: execFileSync(gateBinary, ['trace', folder], { encoding: 'utf8', stdio: 'pipe' }) }
  } catch (e) {
    return { code: (e as { status: number }).status, out: String((e as { stdout: string }).stdout) + String((e as { stderr: string }).stderr) }
  }
}

test('trace finds a part of the editor build stored any way a server would unpack', () => {
  const site = join(tmp, 'site')
  const names = readdirSync(join(built, 'assets'))
  const part = readFileSync(join(built, 'assets', names.find((f) => f.startsWith('routes-'))!))
  const cases: Record<string, [string, Buffer]> = {
    brotli: ['assets/a.js', brotliCompressSync(part)],
    'brotli, by name': ['assets/a.js.br', brotliCompressSync(part)],
    gzip: ['assets/a.js', gzipSync(part)],
    deflate: ['assets/a.js', deflateSync(part)],
    nested: ['assets/a.js', gzipSync(brotliCompressSync(part))],
    zstandard: ['assets/a.js', Buffer.from([0x28, 0xb5, 0x2f, 0xfd, 0x81, 0x92, 0xa3])],
    'no ending': ['assets/a', brotliCompressSync(part)],
    capitals: ['assets/A.JS', brotliCompressSync(part)],
    utf16: ['assets/a.js', Buffer.from(`\ufeff${part}`, 'utf16le')],
    base64: ['assets/a.js', Buffer.from(`new Worker("data:text/javascript;base64,${part.toString('base64')}")`)],
    'as a picture': ['a.png', brotliCompressSync(part)],
  }
  for (const [how, [name, bytes]] of Object.entries(cases)) {
    cpSync(join(web, 'dist'), site, { recursive: true })
    assert.equal(trace(site).code, 0)
    writeFileSync(join(site, name), bytes)
    const found = trace(site)
    assert.equal(found.code, 2, how)
    assert.ok(found.out.includes(name), found.out)
    rmSync(site, { recursive: true })
  }
})

test('trace doesn’t pass a folder that is empty, missing or not a site', () => {
  const empty = join(tmp, 'empty')
  mkdirSync(empty)
  for (const f of [empty, join(tmp, 'nowhere'), join(web, 'src'), built]) {
    const r = trace(f)
    assert.equal(r.code, 1, f)
    assert.match(r.out, /has no index\.html, so it isn't a build of the site/)
  }
})
