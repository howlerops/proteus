// The editor may only ever end up in a build that was asked for by name, twice. Everything else has to
// give the normal build, byte for byte, or stop.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, relative } from 'node:path'
import { after, test } from 'node:test'
import { build, type InlineConfig, loadConfigFromFile, type Plugin, type PluginOption } from 'vite'
import { live } from '../src/index.ts'

const root = join(import.meta.dirname, '../../../examples/workshop/apps/web')
const tmp = mkdtempSync(join(tmpdir(), 'proteus-switch-'))
after(() => rmSync(tmp, { recursive: true }))
const SWITCH = 'PROTEUS_EDITOR_BUILD'
let n = 0

interface Try {
  mode?: string
  env?: Record<string, string>
  /** Replaces the plugins that come first. */
  first?: PluginOption[]
  last?: PluginOption[]
  extra?: InlineConfig
}
async function run(t: Try): Promise<{ files: Map<string, string>; folders: string[] }> {
  const mode = t.mode ?? 'production'
  const home = join(tmp, String(n++))
  const loaded = await loadConfigFromFile({ command: 'build', mode }, join(root, 'vite.config.ts'))
  const flat = (await Promise.all((loaded!.config.plugins as PluginOption[]).flat(9))).flat(9).filter((p): p is Plugin => !!p && 'name' in p)
  const others = flat.filter((p) => !p.name.startsWith('proteus:'))
  const saved = { ...process.env }
  delete process.env[SWITCH]
  Object.assign(process.env, t.env)
  try {
    await build({ root, mode, configFile: false, logLevel: 'silent', ...t.extra, plugins: [...(t.first ?? [live()]), ...others, ...(t.last ?? [])], build: { outDir: join(home, 'dist'), emptyOutDir: true, ...t.extra?.build } })
  } finally {
    for (const k of Object.keys(process.env)) if (!(k in saved)) delete process.env[k]
    Object.assign(process.env, saved)
  }
  const files = new Map<string, string>()
  if (existsSync(home)) for (const f of readdirSync(home, { recursive: true, withFileTypes: true })) if (f.isFile()) files.set(join(f.parentPath, f.name).slice(home.length + 1), createHash('sha256').update(readFileSync(join(f.parentPath, f.name))).digest('hex'))
  return { files, folders: existsSync(home) ? readdirSync(home) : [] }
}
const on = { mode: 'live-edit', env: { [SWITCH]: 'yes' } }
const refused = async (t: Try, why: RegExp) => {
  const next = String(n)
  await assert.rejects(run(t), why)
  assert.ok(!existsSync(join(tmp, next)), 'nothing was written')
}

test('anything short of both switches gives the normal build', async () => {
  const normal = (await run({ first: [] })).files
  assert.ok(normal.size > 3)
  for (const t of [
    {},
    { env: { [SWITCH]: 'yes' } },
    { env: { [SWITCH]: 'yes', MODE: 'live-edit', VITE_MODE: 'live-edit' } },
    // What hosts and pipelines set by themselves.
    { env: { VERCEL: '1', VERCEL_ENV: 'preview', CONTEXT: 'deploy-preview', CF_PAGES: '1', CI: 'true', NODE_ENV: 'production' } },
    { env: { [SWITCH]: 'yes' }, first: [live(), live()] },
    { first: [live({ mode: 'production' } as object)] },
    { first: [live({ enabled: true, sources: {} } as object)], env: { [SWITCH]: 'yes' } },
  ] satisfies Try[]) assert.deepEqual((await run(t)).files, normal, JSON.stringify(t.env))
})

test('a mode that is only nearly right gives no editor', async () => {
  for (const mode of ['live-edti', 'live_edit', 'Live-Edit', 'live-edit ', 'liveedit', 'staging', 'development']) {
    const [withIt, without] = [await run({ mode, env: { [SWITCH]: 'yes' } }), await run({ mode, first: [] })]
    assert.deepEqual(withIt.files, without.files, mode)
  }
})

test('the mode alone is refused, and so is a switch that is only nearly right', async () => {
  await refused({ mode: 'live-edit' }, /PROTEUS_EDITOR_BUILD=yes/)
  for (const v of ['', 'no', 'false', '0', 'true', '1', 'YES', ' yes']) await refused({ mode: 'live-edit', env: { [SWITCH]: v } }, /PROTEUS_EDITOR_BUILD=yes/)
})

test('a config that could mix the two builds is refused', async () => {
  await refused({ ...on, first: [live(), live()] }, /more than once/)
  await refused({ ...on, first: [live({ mode: 'production' } as object)] }, /no option called "mode"/)
  await refused({ ...on, extra: { build: { ssr: true } } }, /runs in the browser/)
  const change = (config: InlineConfig): Plugin => ({ name: 'other', enforce: 'post', config: () => config })
  await refused({ ...on, last: [change({ build: { sourcemap: true } })] }, /source maps/)
  await refused({ ...on, last: [change({ build: { outDir: join(tmp, 'live') } })] }, /where the normal build may go/)
  // The bundler has settings of its own for the same things.
  for (const [output, why] of [[{ dir: join(tmp, 'x') }, /output\.dir/], [{ sourcemap: true }, /source maps/], [{ sourcemap: 'inline' }, /source maps/], [[{ format: 'es' }, { dir: join(tmp, 'y') }], /output\.dir/]] as const) {
    await refused({ ...on, extra: { build: { rolldownOptions: { output: output as object } } } }, why)
    await refused({ ...on, extra: { build: { rollupOptions: { output: output as object } } } }, why)
  }
  await refused({ ...on, extra: { build: { watch: {} } } }, /built once/)
  await refused({ ...on, extra: { build: { lib: { entry: 'src/main.tsx', formats: ['es'] } } } }, /runs in the browser/)
})

test('a page that another plugin leaves in the editor build stops it', async () => {
  const spa: Plugin = { name: 'spa', apply: 'build', closeBundle: { order: 'pre', sequential: true, handler() {
    const out = join(tmp, String(n - 1), 'dist-live-edit')
    writeFileSync(join(out, '404.html'), readFileSync(join(out, 'index.html.editor')))
  } } }
  const at = String(n)
  await assert.rejects(run({ ...on, last: [spa] }), /something wrote 404\.html/)
  assert.deepEqual(readdirSync(join(tmp, at)), [])
})

test('the editor build is never inside the folder that goes online', async () => {
  const plugin = live()[0]!
  const at = (outDir: string) => {
    process.env[SWITCH] = 'yes'
    const c = (plugin.config as (u: object, e: object) => { build: { outDir: string } })({ root, build: { outDir } }, { command: 'build', mode: 'live-edit' })
    delete process.env[SWITCH]
    return relative(repo, c.build.outDir)
  }
  const repo = join(import.meta.dirname, '../../..')
  assert.equal(at('dist'), 'examples/workshop/apps/web/dist-live-edit')
  assert.equal(at('dist/'), 'examples/workshop/apps/web/dist-live-edit')
  assert.equal(at('dist/client'), 'examples/workshop/apps/web/dist-live-edit/client')
  assert.equal(at('../../../../dist/apps/web'), 'dist-live-edit/apps/web')
  assert.equal(at(join(root, 'dist/client')), 'examples/workshop/apps/web/dist-live-edit/client')
})

test('nothing but the two switches is read', () => {
  const source = readFileSync(join(import.meta.dirname, '../src/index.ts'), 'utf8')
  // `react()` rewrites that name inside React's own files.
  const read = source.replace("replaceAll('process.env.NODE_ENV'", '').match(/process\.env\b(\[\w+\]|\.\w+)?|getenv|loadEnv/g)
  assert.deepEqual([...new Set(read)], ['process.env[SWITCH]'], 'a new variable that turns it on has to be a person’s decision')
})

test('the dev server never has it', () => {
  for (const p of live()) {
    const apply = p.apply as (c: object, e: object) => boolean
    assert.equal(apply({}, { command: 'serve', mode: 'live-edit' }), false)
    assert.equal(apply({}, { command: 'build', mode: 'live-edit' }), true)
  }
})

test('two builds of different code never share an id', async () => {
  const swap: Plugin = { name: 'swap', enforce: 'pre', transform: (code, id) => (id.endsWith('job-row.tsx') ? `${code}\n// changed\n` : undefined) }
  const make = async (more: PluginOption[]) => {
    // Ahead of ours, as if the file itself had changed.
    await run({ ...on, first: [...more, live()] })
    return JSON.parse(readFileSync(join(tmp, String(n - 1), 'dist-live-edit.manifest.json'), 'utf8')) as { id: string; files: string[] }
  }
  const one = await make([])
  assert.match(one.id, /^[0-9a-f]{16}$/)
  // Files are numbered as they arrive, which can differ by itself. Look for a build where it doesn't.
  for (let i = 0; i < 6; i++) {
    const two = await make([swap])
    assert.notEqual(two.id, one.id)
    if (two.files.join() === one.files.join()) break
  }
})

test('the editor build goes elsewhere, has no page a web server would show, and lists its files outside', async () => {
  const { files, folders } = await run(on)
  assert.deepEqual(folders.sort(), ['dist-live-edit', 'dist-live-edit.manifest.json'])
  assert.ok(files.has('dist-live-edit/index.html.editor'))
  const kept = join(tmp, String(n - 1), 'dist-live-edit')
  for (const f of files.keys()) if (/\.(js|css)$/.test(f)) assert.match(readFileSync(join(kept, '..', f), 'utf8'), /__LE__/, f)
  assert.ok(![...files.keys()].some((f) => /\.(html|map)$|manifest/.test(f) && f.startsWith('dist-live-edit/')))
})
