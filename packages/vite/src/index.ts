import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { Plugin, ResolvedConfig } from 'vite'
import { classesIn } from './classes.ts'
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
  /** The approved styles' classes that this build's CSS has a rule for. The gate offers no others. */
  classes: string[]
  /** How the core that made the marks counts elements and texts. The gate's core has to count the same way. */
  scan: number
}

const RUNTIME = 'virtual:proteus/runtime'
const RUNTIME_FILE = fileURLToPath(new URL('../runtime.js', import.meta.url))
const OURS = new Set([RUNTIME_FILE, fileURLToPath(new URL('../recorder.js', import.meta.url))])
const REACT = /[\\/]node_modules[\\/](?:react|react-dom|scheduler|react-refresh)[\\/]/
const slash = (p: string) => (sep === '/' ? p : p.split(sep).join('/'))

/**
 * Adds an editor build to a Vite and React app. Put it first in `plugins`.
 *
 * Every other build and the dev server are left exactly as they are. A mistake in how this is set
 * up stops the editor build. It never adds the editor to anything else.
 */
export function live(options: Options = {}): Plugin[] {
  let warned = false
  const apply: Plugin['apply'] = (_, env) => {
    if (env.command !== 'build') return false
    if (env.mode === MODE) return true
    // Said from here because nothing else of this plugin runs in a normal build.
    if (process.env[SWITCH] === 'yes' && !warned) {
      warned = true
      console.warn(`proteus: ${SWITCH}=yes is set, but the mode is "${env.mode}", so this is the normal build, with no editor in it. For the editor build, add --mode ${MODE}.`)
    }
    return false
  }
  const files = new Map<string, number>()
  /** What each file held when its marks were made. */
  const held = new Map<string, string>()
  /** Packages in `sources` that the app really uses. */
  const swapped = new Set<string>()
  /** Variables that the code reads and this mode doesn't have. */
  const unset = new Set<string>()
  /** The names of the app's own pages. */
  const pages = new Set<string>()
  let config: ResolvedConfig
  let repo: string
  let out: string
  /** The folder made for the editor build. Usually the same as `out`. */
  let top: string
  /** The classes of the approved styles. */
  let approved: string[]

  const stop = (why: string): never => {
    throw new Error(`proteus: ${why}. No editor build was made.`)
  }
  const id = () => createHash('sha256').update(JSON.stringify([...files].map(([path]) => [path, held.get(path)]))).digest('hex').slice(0, 16)

  /** The repo path of a source file we may edit, or nothing for dependencies and generated modules. */
  const own = (id: string): string | undefined => {
    const file = id.split('?', 1)[0]!
    if (id.startsWith('\0') || OURS.has(file) || !/\.[cm]?[jt]sx?$/.test(file) || /[\\/]node_modules[\\/]/.test(file)) return
    const path = slash(relative(repo, file))
    return path.startsWith('../') || /\.gen\.[jt]sx?$/.test(path) ? undefined : path
  }
  const number = (path: string) => {
    let n = files.get(path)
    if (n === undefined) files.set(path, (n = files.size))
    return n
  }
  const git = (...args: string[]) => execFileSync('git', args, { cwd: repo, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: Infinity }).trim()
  /** The commit the code is at. Empty in a repo with no commit yet, which only local mode can use. */
  const commit = (): string => {
    try {
      return git('rev-parse', '--verify', '--quiet', 'HEAD')
    } catch {
      try {
        git('symbolic-ref', '--quiet', 'HEAD')
        return ''
      } catch (e) {
        const { code, stderr } = e as { code?: string; stderr?: string }
        return stop(`the editor build is tied to a commit, and ${code === 'ENOENT' ? "Git isn't installed where this build runs" : `Git can't say which one this is: ${stderr?.trim() || String(e)}`}`)
      }
    }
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
        // Vite names every file by where it really is. On a Mac, /tmp itself is a link.
        const root = realpathSync(resolve(user.root ?? process.cwd()))
        repo = findRepo(root) ?? stop(`${root} is not inside a Git repository, and the editor build is tied to a commit`)
        for (const [name, path] of Object.entries(options.sources ?? {})) {
          if (typeof path !== 'string' || !existsSync(join(repo, path))) stop(`the option "sources" gives ${path} as the source of ${name}, and there is no such file. Write the path from the root of the repo, ${repo}`)
        }
        const file = join(repo, 'proteus.json')
        try {
          const policy = loadCore().policy(existsSync(file) ? readFileSync(file, 'utf8') : '{}')
          approved = [...new Set(policy.looks.flatMap((l) => l.options.map((o) => o.class)))]
        } catch (e) {
          stop(`${file} can't be used: ${(e as Error).message}`)
        }
        ;[out, top] = beside(root, repo, resolve(root, user.build?.outDir ?? 'dist'))
        return {
          root,
          build: { outDir: out, sourcemap: false },
          resolve: {
            alias: Object.entries(options.sources ?? {}).map(([name, path]) => ({ find: new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&')}$`), replacement: join(repo, path) })),
          },
        }
      },
      configResolved(resolved) {
        config = resolved
        if (config.plugins.filter((p) => p.name === 'proteus:mark').length !== 1) stop('the plugin is in the config more than once')
        // The gate answers at the top of an address, for the app and for the editor's own files.
        if (config.base !== '/') stop(`"base" is "${config.base}", and the editor only works for an app at the top of its address. If that's where yours is, and only its files come from elsewhere, set "base" to "/" when the mode is "${MODE}"`)
        // Another plugin can still change these after us.
        const builds = [config.build, ...Object.values(config.environments ?? {}).map((e) => e.build)]
        for (const b of builds) {
          if (resolve(config.root, b.outDir) !== out) stop(`it would be written to ${b.outDir}, where the normal build may go`)
          if (b.sourcemap) stop('source maps would show your source to anyone who has the files')
          for (const o of [b.rolldownOptions?.output, b.rollupOptions?.output].flat()) {
            if (o && ('dir' in o || 'file' in o) && (o.dir ?? (o as { file?: string }).file)) stop('`output.dir` or `output.file` would write it where the normal build may go')
            if (o?.sourcemap) stop('source maps would show your source to anyone who has the files')
          }
        }
        if (config.command !== 'build' || config.mode !== MODE) stop('the mode changed while the config was being read')
        for (let dir = resolve(config.root); dir !== repo && dirname(dir) !== dir; dir = dirname(dir)) {
          if (existsSync(join(dir, 'proteus.json'))) config.logger.warn(`proteus: ${join(dir, 'proteus.json')} is ignored. It belongs at the root of the repo, as ${join(repo, 'proteus.json')}.`)
        }
        if (!commit()) config.logger.warn('proteus: this repo has no commit yet, so only `proteus-gate local` can use this editor build.')
      },
      resolveId: {
        order: 'pre',
        handler(id, importer) {
          for (const path of Object.values(options.sources ?? {})) if (id === join(repo, path)) swapped.add(path)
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
          if (path) {
            held.set(path, createHash('sha256').update(code).digest('base64'))
            for (const [, name] of code.matchAll(/\bimport\.meta\.env\.([A-Za-z_]\w*)/g)) if (!(name! in config.env)) unset.add(name!)
          }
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
          // On its own, so that a change that can't run here stops nothing else.
          { tag: 'script', attrs: { src: `${config.base}__live/patch.js?build=${id()}` }, injectTo: 'head-prepend' },
          { tag: 'script', attrs: { type: 'module', src: `${config.base}__live/overlay.js` }, injectTo: 'body' },
        ],
      },
    },
    {
      name: 'proteus:open',
      enforce: 'post',
      apply,
      // What went wrong is easier to find by the names in the code, and these files go to editors only.
      outputOptions: (o) => ({ ...o, keepNames: true }),
      transform: {
        order: 'post',
        handler(code, id) {
          const path = own(id)
          // Adding an import to a CommonJS file or a plain script would change what it is.
          if (!path || !isModule(code, (c) => this.parse(c))) return
          return { code: loadCore().instrument(code, path, number(path), RUNTIME), map: null }
        },
      },
      generateBundle(_, bundle) {
        if (!files.size) stop(`none of this app's own source was found in ${repo}, so nothing could be edited`)
        const unused = Object.entries(options.sources ?? {}).find(([, path]) => !swapped.has(path))
        if (unused) stop(`the option "sources" names ${unused[0]}, and nothing in this app imports it under that name`)
        // Without them the app may not even start, and nothing else would say so.
        if (unset.size) config.logger.warn(`proteus: the code reads ${[...unset].sort().join(', ')} from import.meta.env, and this build has no value for ${unset.size === 1 ? 'it' : 'them'}. Files for other modes, such as .env.production, aren't read. Put test values in .env.${MODE}.`)
        const text = (source: string | Uint8Array) => (typeof source === 'string' ? source : Buffer.from(source).toString('utf8'))
        const styled = new Set<string>()
        for (const file of Object.values(bundle)) {
          if (/\.html?$/.test(file.fileName)) pages.add((file.fileName += PAGE))
          if (file.type === 'asset' && file.fileName.endsWith('.css')) for (const c of classesIn(text(file.source))) styled.add(c)
          // Every file says what it is, so a check on the normal build can find even one of them.
          if (file.type === 'chunk') file.code = `/*__LE__*/${file.code}`
          else if (/\.(css|m?js)$/.test(file.fileName)) file.source = `/*__LE__*/${text(file.source)}`
        }
        const classes = approved.filter((c) => styled.has(c))
        const plain = approved.filter((c) => !styled.has(c))
        if (plain.length && !classes.length) config.logger.warn('proteus: this app\'s CSS has no rule for any of the approved styles, so the editor will only offer words. To offer styles, list classes the app has under "looks" in proteus.json.')
        else if (plain.length) config.logger.warn(`proteus: this app's CSS has no rule for ${plain.length} of the ${approved.length} approved styles, so the editor won't offer them: ${plain.join(', ')}.`)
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
        const at = commit()
        const manifest: Manifest = {
          version: 1,
          id: id(),
          commit: at,
          dirty: at === '' || git('status', '--porcelain', '--untracked-files=no') !== '',
          app: slash(relative(repo, config.root)),
          files: [...files.keys()],
          near,
          classes,
          scan: loadCore().version().scan,
        }
        // Git would commit this build, and Tailwind would add every class it finds here to the normal build.
        mkdirSync(top, { recursive: true })
        writeFileSync(join(top, '.gitignore'), '*\n')
        const list = `${out}.manifest.json`
        writeFileSync(list, unread(manifest))
        try {
          git('check-ignore', '--quiet', list)
        } catch (e) {
          if ((e as { status?: number }).status === 1) config.logger.warn(`proteus: Git doesn't ignore ${slash(relative(repo, list))}. Add this line to .gitignore: *-${MODE}*`)
        }
      },
      closeBundle: {
        order: 'post',
        // The last look, at what is really on disk. Other plugins may have written files of their own.
        handler() {
          if (!existsSync(out)) return
          const left: string[] = []
          for (const f of readdirSync(out, { recursive: true, withFileTypes: true })) {
            if (f.isDirectory() || !/\.(html?|map)$/.test(f.name)) continue
            const file = join(f.parentPath, f.name)
            const name = slash(relative(out, file))
            const original = config.publicDir && config.build.copyPublicDir ? join(config.publicDir, name) : ''
            if (!existsSync(original) || !readFileSync(original).equals(readFileSync(file))) {
              rmSync(out, { recursive: true })
              rmSync(`${out}.manifest.json`, { force: true })
              stop(`something wrote ${name} into it, which a web server would show. Leave that step out when the mode is "${MODE}"`)
            }
            // The app's own page wins over a public one of the same name, as in the normal build.
            if (!name.endsWith('.map') && !pages.has(name + PAGE)) renameSync(file, file + PAGE)
            else rmSync(file)
            if (name.endsWith('.map')) left.push(name)
          }
          if (left.length) config.logger.warn(`proteus: left out of the editor build, because the gate serves no .map files: ${left.join(', ')}.`)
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
    return { code: `${code}\n@source inline(${JSON.stringify(approved.join(' '))});\n`, map: null }
  }
}

/** Whether plain JavaScript is an ES module, going by what it says rather than by its name. */
function isModule(code: string, parse: (code: string) => { body: { type: string }[] }): boolean {
  if (!/\b(?:import|export)\b/.test(code)) return false
  // Reading a file twice takes time, so only where there's doubt.
  return !/\b(?:module|exports|require)\b/.test(code) || parse(code).body.some((s) => /^(?:Import|Export)/.test(s.type))
}

/** The manifest as JSON that Tailwind finds no class names in, though it lists some. */
function unread(manifest: Manifest): string {
  const hide = (letter: string) => `\\u${letter.charCodeAt(0).toString(16).padStart(4, '0')}`
  return JSON.stringify(manifest).replace(/"(?:[^"\\]|\\.)*":?/g, (text) => (text.endsWith(':') ? text : text.replace(/(?<![\w\\])[a-z]/gi, hide)))
}

/**
 * Next to the folder that goes online, never inside it: `dist/client` becomes `dist-live-edit/client`.
 * Also gives the part of that path which is only ever ours.
 */
function beside(root: string, repo: string, out: string): [out: string, top: string] {
  for (const from of [root, repo]) {
    const [first, ...rest] = relative(from, out).split(sep)
    if (first && first !== '..' && !isAbsolute(first)) {
      const top = join(from, `${first}-${MODE}`)
      return [join(top, ...rest), top]
    }
  }
  return [`${out}-${MODE}`, `${out}-${MODE}`]
}

function findRepo(from: string): string | undefined {
  for (let dir = from; ; dir = dirname(dir)) {
    if (existsSync(join(dir, '.git'))) return dir
    if (dirname(dir) === dir) return
  }
}

export default live
