import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { Plugin, ResolvedConfig } from 'vite'
import { loadCore } from './core.ts'

/**
 * An editor build needs both of these, said on purpose: `vite build --mode live-edit`, with
 * `PROTEUS_EDITOR_BUILD=yes` around it. Neither can be renamed or set from the config.
 */
const MODE = 'live-edit'
const SWITCH = 'PROTEUS_EDITOR_BUILD'
/** Added to the name of every page, so no web server shows one if these files are put online by mistake. */
const PAGE = '.editor'

export interface Options {
  /** Packages that ship built files, and the source to use for them in the editor build. Paths are from the repo root. */
  sources?: Record<string, string>
}

/** The list of files behind an editor build. Written beside the build, never served. */
export interface Manifest {
  version: 1
  /** Differs between any two builds whose marks could mean different things. */
  id: string
  commit: string
  /** True when the working tree had changes, so the commit alone doesn't describe the build. */
  dirty: boolean
  app: string
  files: string[]
  near: number[][]
}

const RUNTIME = 'virtual:proteus/runtime'
const RUNTIME_FILE = fileURLToPath(new URL('../runtime.js', import.meta.url))
const REACT = /[\\/]node_modules[\\/](?:react|react-dom|scheduler|react-refresh)[\\/]/
const slash = (p: string) => (sep === '/' ? p : p.split(sep).join('/'))

/**
 * Adds an editor build to a Vite and React app. Put it first in `plugins`.
 *
 * Every other build and the dev server are left exactly as they are. A mistake in how this is set
 * up stops the editor build. It never adds the editor to anything else.
 */
export function live(options: Options = {}): Plugin[] {
  const apply: Plugin['apply'] = (_, env) => env.command === 'build' && env.mode === MODE
  const files = new Map<string, number>()
  /** What each file held when its marks were made. */
  const held = new Map<string, string>()
  let config: ResolvedConfig
  let repo: string

  const stop = (why: string): never => {
    throw new Error(`proteus: ${why}. No editor build was made.`)
  }
  const id = () => createHash('sha256').update(JSON.stringify([...files].map(([path]) => [path, held.get(path)]))).digest('hex').slice(0, 16)

  /** The repo path of a source file we may edit, or nothing for dependencies and generated modules. */
  const own = (id: string): string | undefined => {
    const file = id.split('?', 1)[0]!
    if (id.startsWith('\0') || file === RUNTIME_FILE || !/\.[cm]?[jt]sx?$/.test(file) || /[\\/]node_modules[\\/]/.test(file)) return
    const path = slash(relative(repo, file))
    return path.startsWith('../') || /\.gen\.[jt]sx?$/.test(path) ? undefined : path
  }
  const number = (path: string) => {
    let n = files.get(path)
    if (n === undefined) files.set(path, (n = files.size))
    return n
  }

  return [
    {
      name: 'proteus:mark',
      enforce: 'pre',
      apply,
      config(user, env) {
        if (process.env[SWITCH] !== 'yes') stop(`mode "${MODE}" makes the editor build, which only signed-in editors may be sent. If you meant that, set ${SWITCH}=yes as well`)
        if (env.isSsrBuild || user.build?.ssr || user.build?.lib || user.build?.watch) stop('the editor build only works for an app that runs in the browser, built once')
        const unknown = Object.keys(options).find((k) => k !== 'sources')
        if (unknown) stop(`there is no option called "${unknown}"`)
        const root = resolve(user.root ?? process.cwd())
        repo = findRepo(root)
        return {
          build: { outDir: beside(root, repo, resolve(root, user.build?.outDir ?? 'dist')), sourcemap: false },
          resolve: {
            alias: Object.entries(options.sources ?? {}).map(([name, path]) => ({ find: new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&')}$`), replacement: join(repo, path) })),
          },
        }
      },
      configResolved(resolved) {
        config = resolved
        if (config.plugins.filter((p) => p.name === 'proteus:mark').length !== 1) stop('the plugin is in the config more than once')
        // Another plugin can still change these after us.
        const builds = [config.build, ...Object.values(config.environments ?? {}).map((e) => e.build)]
        for (const b of builds) {
          const out = b.outDir
          if (!resolve(config.root, out).split(sep).some((part) => part.endsWith(`-${MODE}`))) stop(`it would be written to ${out}, where the normal build may go`)
          if (b.sourcemap) stop('source maps would show your source to anyone who has the files')
          for (const o of [b.rolldownOptions?.output, b.rollupOptions?.output].flat()) {
            if (o && ('dir' in o || 'file' in o) && (o.dir ?? (o as { file?: string }).file)) stop('`output.dir` or `output.file` would write it where the normal build may go')
            if (o?.sourcemap) stop('source maps would show your source to anyone who has the files')
          }
        }
        if (config.command !== 'build' || config.mode !== MODE) stop('the mode changed while the config was being read')
      },
      resolveId: {
        order: 'pre',
        handler(id, importer) {
          if (id === RUNTIME) return RUNTIME_FILE
          // One React on the page: the app's, wherever this plugin was installed.
          if (importer === RUNTIME_FILE && /^react(\/|$)/.test(id)) return this.resolve(id, join(config.root, 'index.html'), { skipSelf: true })
        },
      },
      transform: {
        order: 'pre',
        handler(code, id) {
          if (REACT.test(id)) return react(code, id)
          if (/\.css$/.test(id.split('?', 1)[0]!)) return styles(code)
          const path = own(id)
          if (path) held.set(path, createHash('sha256').update(code).digest('base64'))
          if (!path || !/\.[jt]sx$/.test(path) || !code.includes('<')) return
          return { code: loadCore().mark(code, path, number(path)), map: null }
        },
      },
      transformIndexHtml: {
        // After Vite has bundled the page's own scripts: these two come from the gate.
        order: 'post',
        // Before the app, so a person's changes are in place the first time each part draws.
        handler: () => [
          { tag: 'script', attrs: { src: `${config.base}__live/start.js?build=${id()}` }, injectTo: 'head-prepend' },
          { tag: 'script', attrs: { type: 'module', src: `${config.base}__live/overlay.js` }, injectTo: 'body' },
        ],
      },
    },
    {
      name: 'proteus:open',
      enforce: 'post',
      apply,
      transform: {
        order: 'post',
        handler(code, id) {
          const path = own(id)
          if (!path) return
          return { code: loadCore().instrument(code, path, number(path), RUNTIME), map: null }
        },
      },
      generateBundle(_, bundle) {
        for (const out of Object.values(bundle)) {
          if (/\.html?$/.test(out.fileName)) out.fileName += PAGE
          // Every file says what it is, so a check on the normal build can find even one of them.
          if (out.type === 'chunk') out.code = `/*__LE__*/${out.code}`
          else if (/\.(css|m?js)$/.test(out.fileName)) out.source = `/*__LE__*/${typeof out.source === 'string' ? out.source : Buffer.from(out.source).toString('utf8')}`
        }
        const near: number[][] = [...files].map(() => [])
        for (const id of this.getModuleIds()) {
          const path = own(id)
          const from = path === undefined ? undefined : files.get(path)
          if (from === undefined) continue
          const info = this.getModuleInfo(id)
          for (const to of [...(info?.importedIds ?? []), ...(info?.dynamicallyImportedIds ?? [])]) {
            const n = files.get(own(to) ?? '')
            if (n !== undefined && n !== from && !near[from]!.includes(n)) near[from]!.push(n)
          }
        }
        const git = (...args: string[]) => {
          try {
            return execFileSync('git', args, { cwd: repo, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim()
          } catch {
            return ''
          }
        }
        const manifest: Manifest = {
          version: 1,
          id: id(),
          commit: git('rev-parse', 'HEAD'),
          dirty: git('status', '--porcelain', '--untracked-files=no') !== '',
          app: slash(relative(repo, config.root)),
          files: [...files.keys()],
          near,
        }
        const out = resolve(config.root, config.build.outDir) + '.manifest.json'
        mkdirSync(dirname(out), { recursive: true })
        writeFileSync(out, JSON.stringify(manifest))
      },
      closeBundle: {
        order: 'post',
        // The last look, at what is really on disk. Other plugins may have written files of their own.
        handler() {
          const out = resolve(config.root, config.build.outDir)
          if (!existsSync(out)) return
          const bad = readdirSync(out, { recursive: true, encoding: 'utf8' }).find((f) => /\.(html?|map)$/.test(f))
          if (!bad) return
          rmSync(out, { recursive: true })
          rmSync(`${out}.manifest.json`, { force: true })
          stop(`something wrote ${bad} into it, which a web server would show. Leave that step out when the mode is "${MODE}"`)
        },
      },
    },
  ]

  /**
   * Swapping parts in place needs React's development build. Only React's own files change:
   * the app still sees a production build, and strict mode stays inert, as it is for customers.
   */
  function react(code: string, id: string) {
    let out = code.replaceAll('process.env.NODE_ENV', '"development"')
    if (/react\.development\.js$/.test(id)) out = out.replace(/exports\.StrictMode\s*=\s*REACT_STRICT_MODE_TYPE/, 'exports.StrictMode = REACT_FRAGMENT_TYPE')
    if (out !== code) return { code: out, map: null }
  }

  /** Tailwind only makes styles it finds in use, so ask for the approved ones as well. */
  function styles(code: string) {
    if (!/@import\s+["']tailwindcss/.test(code)) return
    const file = join(repo, 'proteus.json')
    const policy = loadCore().policy(existsSync(file) ? readFileSync(file, 'utf8') : '{}')
    const classes = policy.looks.flatMap((l) => l.options.map((o) => o.class))
    return { code: `${code}\n@source inline(${JSON.stringify(classes.join(' '))});\n`, map: null }
  }
}

/** Next to the folder that goes online, never inside it: `dist/client` becomes `dist-live-edit/client`. */
function beside(root: string, repo: string, out: string): string {
  for (const from of [root, repo]) {
    const [first, ...rest] = relative(from, out).split(sep)
    if (first && first !== '..' && !isAbsolute(first)) return join(from, `${first}-${MODE}`, ...rest)
  }
  return `${out}-${MODE}`
}

function findRepo(from: string): string {
  for (let dir = from; ; dir = dirname(dir)) {
    if (existsSync(join(dir, '.git'))) return dir
    if (dirname(dir) === dir) throw new Error(`proteus: ${from} is not inside a Git repository`)
  }
}

export default live
