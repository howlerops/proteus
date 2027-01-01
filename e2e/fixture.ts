// A whole setup on one machine: the sample app's API, a Git remote, and a gate in front of both builds.
import { type ChildProcess, execFileSync, spawn, spawnSync } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import net from 'node:net'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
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
  /** How the stand-in for GitHub answers the next request for a pull request, if not well. */
  github: { next?: { status: number; body: object } | 'opens it, and the answer gets lost' }
  /** The gate's own clone, and the folder of the normal site. */
  clone: string
  site: string
  /** Everything the gate has said since it was last started. */
  log(): string
  /** Stops the gate at once, or starts it again as it was. */
  kill(): Promise<void>
  /** With other flags of its own, if given. */
  restart(args?: string[]): Promise<void>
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
  /** Settles once such a slow fetch is under way. */
  fetching(): Promise<void>
  /** Edits a file on main, as a developer would. */
  develop(path: string, change: (text: string) => string): string
  /** Serves a new release made from a commit. */
  release(commit: string): Promise<void>
  close(): void
}

/** Whether this kernel can hold a program to its folders and ports. Every machine that runs these for real can. */
export const confines = spawnSync(gateBinary, ['confined', '--', 'true']).status === 0

export interface Options {
  port: number
  /** False for a team whose code host the gate can't open pull requests on. */
  host?: boolean
  /** On top of the usual settings for asking an agent. */
  ask?: Record<string, unknown>
  /** In place of the sample app's own API, for previews. */
  previewApi?: string
  /** More files in the repo, by path. */
  files?: Record<string, string>
  /** Written over the editor build's manifest. */
  manifest?: object
  env?: Record<string, string>
  args?: string[]
}

/** Nothing on this machine changes how Git behaves here. */
const quiet = { GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_SYSTEM: '/dev/null' }

export async function world(options: Options): Promise<World> {
  for (const need of [gateBinary, join(root, web, 'dist-live-edit'), join(root, web, 'dist'), join(root, 'packages/overlay/dist/overlay.js')]) {
    if (!existsSync(need)) throw new Error(`${need} is missing. Run pnpm build, pnpm example and cargo build first.`)
  }
  const dir = mkdtempSync(join(tmpdir(), 'proteus-e2e-'))
  const work = join(dir, 'work')
  const remote = join(dir, 'remote.git')
  const run = (cwd: string, ...args: string[]) => execFileSync('git', ['-c', 'user.name=Dev', '-c', 'user.email=dev@example.com', ...args], { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env, ...quiet } }).trim()
  mkdirSync(work)
  const tracked = run(root, 'ls-files', '--cached', '--others', '--exclude-standard', 'examples/workshop').split('\n')
  for (const f of tracked) if (existsSync(join(root, f))) cpSync(join(root, f), join(work, f), { recursive: true })
  for (const [f, text] of Object.entries(options.files ?? {})) (mkdirSync(dirname(join(work, f)), { recursive: true }), writeFileSync(join(work, f), text))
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
  const hub: World['github'] = {}
  const link = (n: number) => `http://127.0.0.1/workshop/app/pull/${n}`
  const github = http.createServer(async (req, res) => {
    let body = ''
    for await (const c of req) body += c
    const say = (status: number, v: object) => res.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(v))
    if (!req.url!.startsWith('/repos/workshop/app/pulls') || req.headers.authorization !== 'Bearer sample-github-token') return void say(401, { message: 'Bad credentials' })
    const open = (head: string) => pulls.findIndex((p) => p.head === head) + 1
    if (req.method === 'GET') {
      const head = new URL(req.url!, 'http://x').searchParams.get('head')!.replace('workshop:', '')
      return void say(200, open(head) ? [{ html_url: link(open(head)), head: { ref: head } }] : [])
    }
    const next = hub.next
    hub.next = undefined
    if (typeof next === 'object') return void say(next.status, next.body)
    const pull = JSON.parse(body) as World['pulls'][number]
    if (open(pull.head)) return void say(422, { message: 'Validation Failed', errors: [{ message: `A pull request already exists for workshop:${pull.head}.` }] })
    pulls.push(pull)
    if (next) return void req.socket.destroy()
    say(201, { html_url: link(pulls.length) })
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
    ...options.ask,
  }))

  const app = `http://app.localhost:${options.port}`
  const gate = `http://gate.localhost:${options.port}`
  const locked = `http://preview.localhost:${options.port}`
  const data = join(dir, 'data')
  let child: ChildProcess | undefined
  let serving = ''
  let said = ''
  let last = ''
  let extra = options.args ?? []
  const stop = async (signal: NodeJS.Signals) => {
    const old = child
    if (!old || old.exitCode !== null || old.signalCode) return
    old.removeAllListeners('exit')
    const gone = new Promise((ok) => old.once('exit', ok))
    old.kill(signal)
    await gone
  }
  const start = async (commit: string) => {
    await stop('SIGTERM')
    last = commit
    said = ''
    const editor = (serving = join(dir, `editor-${commit}`))
    if (!existsSync(editor)) cpSync(join(root, web, 'dist-live-edit'), editor, { recursive: true })
    const manifest = JSON.parse(readFileSync(join(root, web, 'dist-live-edit.manifest.json'), 'utf8'))
    writeFileSync(`${editor}.manifest.json`, JSON.stringify({ ...manifest, commit, dirty: false, ...options.manifest }))
    child = spawn(gateBinary, [
      'serve', '--repo', join(dir, 'clone'), '--editor', editor, '--site', site, '--overlay', join(root, 'packages/overlay/dist/overlay.js'),
      '--data', data, '--listen', `127.0.0.1:${options.port}`, '--app-origin', app, '--gate-origin', gate, '--proxy', `/graphql=http://127.0.0.1:${api.port}`,
      '--app-csp', CSP, ...(options.host === false ? [] : ['--github', 'workshop/app', '--github-token-file', join(dir, 'token'), '--github-api', `http://127.0.0.1:${githubPort}`]),
      '--preview-origin', locked, '--preview-api', options.previewApi ?? `http://127.0.0.1:${api.port}/graphql`, '--preview-token-file', join(dir, 'preview-token'), '--ask', join(dir, 'ask.json'),
      ...extra,
      // The secret is there to be missed: an agent that could see the gate's variables would find it.
    ], { stdio: ['ignore', 'ignore', 'pipe'], env: { ...process.env, ...quiet, SAMPLE_SECRET: 'the gate knows this', ...options.env } })
    await new Promise<void>((ok, fail) => {
      child!.stderr!.on('data', (d: Buffer) => {
        const s = d.toString()
        said += s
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
    app, gate, data, locked, remote, site,
    clone: join(dir, 'clone'),
    github: hub,
    log: () => said,
    kill: () => stop('SIGKILL'),
    restart(args) {
      if (args) extra = args
      return start(last)
    },
    get editor() {
      return serving
    },
    api, pulls, outside, cli,
    preview: (owner, from) => `${app}/__live/preview/${cli('preview', '--data', data, '--owner', owner, from).out.trim()}`,
    invite: (email, name) => cli('invite', '--data', data, '--gate-origin', gate, '--name', name, email).out.trim(),
    git: (...args) => run(remote, ...args),
    slowFetch(ms) {
      const pack = join(dir, 'upload-pack')
      rmSync(`${pack}-started`, { force: true })
      writeFileSync(pack, `#!/bin/sh\ntouch ${pack}-started\nsleep ${ms / 1000}\nexec git-upload-pack "$@"\n`, { mode: 0o755 })
      run(join(dir, 'clone'), 'config', 'remote.origin.uploadpack', pack)
      return () => void run(join(dir, 'clone'), 'config', '--unset', 'remote.origin.uploadpack')
    },
    async fetching() {
      const mark = join(dir, 'upload-pack-started')
      for (let i = 0; i < 500 && !existsSync(mark); i++) await new Promise((ok) => setTimeout(ok, 20))
      if (!existsSync(mark)) throw new Error('nothing was fetched')
      rmSync(mark)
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
      // The clone is left as it is. Getting the commit is up to the gate.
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
