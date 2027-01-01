// Small apps in Git repos of their own, for what the sample app can't show: it sits inside this repo.
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { after } from 'node:test'
import { build, createLogger, type InlineConfig, type PluginOption } from 'vite'
import { live, type Manifest } from '../src/index.ts'

const installed = join(import.meta.dirname, '../../../examples/workshop/apps/web/node_modules')
const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'proteus-app-')))
after(() => rmSync(tmp, { recursive: true }))
let n = 0

const HTML = '<!doctype html><html lang="en"><head><title>t</title></head><body><div id="root"></div><script type="module" src="/src/main.jsx"></script></body></html>'
const MAIN = "import { createRoot } from 'react-dom/client'\nimport App from './App.jsx'\ncreateRoot(document.getElementById('root')).render(<App />)\n"
const APP = 'export default function App() {\n  return <h1>Hello</h1>\n}\n'

export const git = (dir: string, ...args: string[]) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@localhost', '-c', 'commit.gpgSign=false', ...args], { cwd: dir, encoding: 'utf8' })

export function write(dir: string, files: Record<string, string>) {
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, path)), { recursive: true })
    writeFileSync(join(dir, path), text)
  }
}

/** Puts packages this repo already has into a folder's node_modules, so nothing is downloaded. */
export function link(dir: string, names: Record<string, string>) {
  for (const [name, from] of Object.entries(names)) {
    mkdirSync(dirname(join(dir, 'node_modules', name)), { recursive: true })
    symlinkSync(realpathSync(from), join(dir, 'node_modules', name))
  }
}
export const has = (...names: string[]) => Object.fromEntries(names.map((n) => [n, join(installed, n)]))

/** A repo with one app at its root. `git: 'none'` leaves Git out, and `'empty'` makes no commit. */
export function app(files: Record<string, string> = {}, how: { git?: 'none' | 'empty' } = {}): string {
  const dir = join(tmp, String(n++), 'app')
  write(dir, { 'index.html': HTML, 'src/main.jsx': MAIN, 'src/App.jsx': APP, '.gitignore': 'node_modules\ndist\n', 'package.json': '{ "name": "small", "type": "module" }', ...files })
  link(dir, has('react', 'react-dom', 'tailwindcss'))
  if (how.git !== 'none') git(dir, 'init', '-q', '-b', 'main')
  if (!how.git) commit(dir)
  return dir
}
export function commit(dir: string) {
  git(dir, 'add', '-A')
  git(dir, 'commit', '-qm', 'x')
}

export interface Made {
  said: string
  manifest: Manifest
}
/** An editor build, unless `mode` says otherwise. */
export async function make(root: string, t: { mode?: string; live?: PluginOption; plugins?: PluginOption[]; config?: InlineConfig; env?: Record<string, string> } = {}): Promise<Made> {
  const said: string[] = []
  const logger = createLogger('silent')
  logger.info = logger.warn = logger.warnOnce = logger.error = (m) => void said.push(m)
  const saved = { ...process.env }
  Object.assign(process.env, { PROTEUS_EDITOR_BUILD: 'yes', ...t.env })
  try {
    await build({ root, mode: t.mode ?? 'live-edit', configFile: false, customLogger: logger, ...t.config, plugins: [t.live ?? live(), ...(t.plugins ?? [])] })
  } finally {
    for (const k of Object.keys(process.env)) if (!(k in saved)) delete process.env[k]
    Object.assign(process.env, saved)
  }
  const list = join(root, 'dist-live-edit.manifest.json')
  return { said: said.join('\n'), manifest: existsSync(list) ? (JSON.parse(readFileSync(list, 'utf8')) as Manifest) : (undefined as never) }
}

export const files = (dir: string) =>
  Object.fromEntries(
    readdirSync(dir, { recursive: true, withFileTypes: true })
      .filter((f) => f.isFile())
      .map((f) => join(f.parentPath, f.name))
      .sort()
      .map((f) => [f.slice(dir.length + 1), readFileSync(f, 'utf8')]),
  )
/** The same, but short, so a difference can be read. */
export const sums = (dir: string) => Object.fromEntries(Object.entries(files(dir)).map(([f, t]) => [f, createHash('sha256').update(t).digest('hex').slice(0, 12)]))
