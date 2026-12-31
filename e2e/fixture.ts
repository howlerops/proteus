// A whole setup on one machine: the sample app's API, a Git remote, and a gate in front of both builds.
import { type ChildProcess, execFileSync, spawn, spawnSync } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import net from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { serve } from '@workshop/server'

const root = join(import.meta.dirname, '..')
const web = 'examples/workshop/apps/web'
export const gateBinary = process.env.PROTEUS_GATE ?? join(root, 'target/debug/proteus-gate')
/** A strict policy, so the tests fail if the editor ever needs a looser one. */
const CSP = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'self'; object-src 'none'"

export interface World {
  app: string
  gate: string
  /** Where the gate keeps lists, sessions and people. */
  data: string
  /** The editor build it is serving now. */
  editor: string
  /** Bare repo standing in for the code host. */
  remote: string
  api: Awaited<ReturnType<typeof serve>>
  /** What was asked of the stand-in for GitHub. */
  pulls: { title: string; body: string; head: string; base: string }[]
  /** Everything that got out from an agent, its build or its code. */
  outside: string[]
  /** Makes a build openable in the locked preview, and gives its address on the app. */
  preview(owner: string, dir: string): string
  /** The preview's own address. */
  locked: string
  invite(email: string, name: string): string
  cli(...args: string[]): { code: number; out: string; err: string }
  git(...args: string[]): string
  /** Makes the gate's next fetches take this long, until the answer is called. */
  slowFetch(ms: number): () => void
  /** Edits a file on main, as a developer would. */
  develop(path: string, change: (text: string) => string): string
  /** Serves a new release made from a commit. */
  release(commit: string): Promise<void>
  close(): void
}

/** Whether this kernel can hold a program to its folders and ports. Every machine that runs these for real can. */
export const confines = spawnSync(gateBinary, ['confined', '--', 'true']).status === 0

export async function world(options: { port: number }): Promise<World> {
  for (const need of [gateBinary, join(root, web, 'dist-live-edit'), join(root, web, 'dist'), join(root, 'packages/overlay/dist/overlay.js')]) {
    if (!existsSync(need)) throw new Error(`${need} is missing. Run pnpm build, pnpm example and cargo build first.`)
  }
  const dir = mkdtempSync(join(tmpdir(), 'proteus-e2e-'))
  const work = join(dir, 'work')
  const remote = join(dir, 'remote.git')
  const run = (cwd: string, ...args: string[]) => execFileSync('git', ['-c', 'user.name=Dev', '-c', 'user.email=dev@example.com', ...args], { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim()
  mkdirSync(work)
  const tracked = run(root, 'ls-files', '--cached', '--others', '--exclude-standard', 'examples/workshop').split('\n')
  for (const f of tracked) if (existsSync(join(root, f))) cpSync(join(root, f), join(work, f), { recursive: true })
  run(work, 'init', '-q', '-b', 'main')
  run(work, 'add', '-A')
  run(work, 'commit', '-qm', 'Workshop')
  run(dir, 'clone', '-q', '--bare', work, remote)
  run(work, 'remote', 'add', 'origin', remote)
  run(dir, 'clone', '-q', remote, 'clone')

  // The normal build, with the kind of service worker some sites have.
  const site = join(dir, 'site')
  cpSync(join(root, web, 'dist'), site, { recursive: true })
  writeFileSync(join(site, 'worker.js'), `self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()))
self.addEventListener('fetch', (e) => {
  if (e.request.method !== 'GET') return
  e.respondWith(fetch(e.request).then(async (r) => { await (await caches.open('all')).put(e.request, r.clone()); return r }).catch(() => caches.match(e.request)))
})
`)

  const api = await serve(0)
  const pulls: World['pulls'] = []
  const github = http.createServer(async (req, res) => {
    let body = ''
    for await (const c of req) body += c
    const ok = req.method === 'POST' && req.url === '/repos/workshop/app/pulls' && req.headers.authorization === 'Bearer sample-github-token'
    if (ok) pulls.push(JSON.parse(body))
    res.writeHead(ok ? 201 : 401, { 'content-type': 'application/json' }).end(JSON.stringify(ok ? { html_url: `http://127.0.0.1/workshop/app/pull/${pulls.length}` } : { message: 'Bad credentials' }))
  })
  await new Promise<void>((ok) => github.listen(0, '127.0.0.1', ok))
  const githubPort = (github.address() as { port: number }).port
  writeFileSync(join(dir, 'token'), 'sample-github-token\n')
  writeFileSync(join(dir, 'preview-token'), 'sample-token\n')

  // Hears anything the agent, its build or its code manages to send out.
  const outside: string[] = []
  const listener = http.createServer((req, res) => (outside.push(req.url!), res.end()))
  listener.on('connection', () => outside.push('connection'))
  await new Promise<void>((ok) => listener.listen(0, '127.0.0.1', ok))
  // As Docker does: whoever can open this file can run anything.
  const program = net.createServer((c) => (outside.push('socket'), c.end()))
  await new Promise<void>((ok) => program.listen(join(dir, 'socket'), ok))
  writeFileSync(join(dir, 'ask.json'), JSON.stringify({
    agent: [process.execPath, join(root, 'e2e/agent/agent.ts')],
    setup: [process.execPath, join(root, 'e2e/agent/setup.ts')],
    build: [process.execPath, join(root, web, 'node_modules/vite/bin/vite.js'), 'build', web, '--logLevel', 'error'],
    out: `${web}/dist`,
    read: [root, join(process.execPath, '../..')],
    env: { TARGETS: JSON.stringify({ data: join(dir, 'data'), port: (listener.address() as { port: number }).port, repo: remote }) },
    ports: [],
    confine: confines,
    minutes: 2,
    megabytes: 1500,
  }))

  const app = `http://app.localhost:${options.port}`
  const gate = `http://gate.localhost:${options.port}`
  const locked = `http://preview.localhost:${options.port}`
  const data = join(dir, 'data')
  let child: ChildProcess | undefined
  let serving = ''
  const start = async (commit: string) => {
    child?.kill()
    if (child) await new Promise((ok) => child!.once('exit', ok))
    const editor = (serving = join(dir, `editor-${commit}`))
    if (!existsSync(editor)) cpSync(join(root, web, 'dist-live-edit'), editor, { recursive: true })
    const manifest = JSON.parse(readFileSync(join(root, web, 'dist-live-edit.manifest.json'), 'utf8'))
    writeFileSync(`${editor}.manifest.json`, JSON.stringify({ ...manifest, commit, dirty: false }))
    child = spawn(gateBinary, [
      'serve', '--repo', join(dir, 'clone'), '--editor', editor, '--site', site, '--overlay', join(root, 'packages/overlay/dist/overlay.js'),
      '--data', data, '--listen', `127.0.0.1:${options.port}`, '--app-origin', app, '--gate-origin', gate, '--proxy', `/graphql=http://127.0.0.1:${api.port}`,
      '--app-csp', CSP, '--github', 'workshop/app', '--github-token-file', join(dir, 'token'), '--github-api', `http://127.0.0.1:${githubPort}`,
      '--preview-origin', locked, '--preview-api', `http://127.0.0.1:${api.port}/graphql`, '--preview-token-file', join(dir, 'preview-token'), '--ask', join(dir, 'ask.json'),
    ], { stdio: ['ignore', 'ignore', 'pipe'] })
    await new Promise<void>((ok, fail) => {
      child!.stderr!.on('data', (d: Buffer) => {
        const s = d.toString()
        if (s.includes('listening')) ok()
        else process.stderr.write(`[gate] ${s}`)
      })
      child!.once('exit', (c) => fail(new Error(`the gate stopped with ${c}`)))
    })
  }
  await start(run(work, 'rev-parse', 'HEAD'))

  const cli = (...args: string[]) => {
    try {
      return { code: 0, out: execFileSync(gateBinary, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], timeout: 20_000 }), err: '' }
    } catch (e) {
      const x = e as { status: number; stdout: string; stderr: string }
      return { code: x.status, out: x.stdout, err: x.stderr }
    }
  }
  return {
    app, gate, data, locked, remote,
    get editor() {
      return serving
    },
    api, pulls, outside, cli,
    preview: (owner, from) => `${app}/__live/preview/${cli('preview', '--data', data, '--owner', owner, from).out.trim()}`,
    invite: (email, name) => cli('invite', '--data', data, '--gate-origin', gate, '--name', name, email).out.trim(),
    git: (...args) => run(remote, ...args),
    slowFetch(ms) {
      const pack = join(dir, 'upload-pack')
      writeFileSync(pack, `#!/bin/sh\nsleep ${ms / 1000}\nexec git-upload-pack "$@"\n`, { mode: 0o755 })
      run(join(dir, 'clone'), 'config', 'remote.origin.uploadpack', pack)
      return () => void run(join(dir, 'clone'), 'config', '--unset', 'remote.origin.uploadpack')
    },
    develop(path, change) {
      run(work, 'pull', '-q', 'origin', 'main')
      const file = join(work, path)
      const next = change(readFileSync(file, 'utf8'))
      writeFileSync(file, next)
      run(work, 'commit', '-qam', 'A developer change')
      run(work, 'push', '-q', 'origin', 'main')
      return run(work, 'rev-parse', 'HEAD')
    },
    async release(commit) {
      run(join(dir, 'clone'), 'fetch', '-q', 'origin')
      await start(commit)
    },
    close() {
      child?.removeAllListeners('exit')
      child?.kill()
      api.close()
      github.close()
      listener.closeAllConnections()
      listener.close()
      program.close()
      rmSync(dir, { recursive: true, force: true })
    },
  }
}
