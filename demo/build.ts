// Packs the sample app, the toolbar and the core into a folder of plain files. There is no server:
// the same core the gate runs is compiled to WebAssembly and keeps the list in the page.
import { copyFileSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { build, type Plugin } from 'vite'

const root = join(import.meta.dirname, '..')
const web = join(root, 'examples/workshop/apps/web')
const out = join(import.meta.dirname, 'dist')
rmSync(out, { recursive: true, force: true })
mkdirSync(out, { recursive: true })

/** The demo can be opened at any address, so the router keeps its place in memory. */
const inMemory: Plugin = {
  name: 'demo:memory-history',
  enforce: 'pre',
  transform(code, id) {
    if (!id.endsWith('/web/src/main.tsx')) return
    return code.replace('createRouter, ', 'createMemoryHistory, createRouter, ').replace('createRouter({ ', 'createRouter({ history: createMemoryHistory(), ')
  },
}
process.env.PROTEUS_EDITOR_BUILD = 'yes'
await build({ root: web, mode: 'live-edit', base: './', logLevel: 'warn', plugins: [inMemory], build: { outDir: join(web, 'dist-demo'), emptyOutDir: true, modulePreload: false, chunkSizeWarningLimit: 2000 } })
const built = join(web, 'dist-demo-live-edit')
const { commit: _, dirty: __, version: ___, ...manifest } = JSON.parse(readFileSync(`${built}.manifest.json`, 'utf8')) as { commit: string; dirty: boolean; version: number; app: string; files: string[]; near: number[][] }
const files = Object.fromEntries(manifest.files.map((f) => [f, readFileSync(join(root, f), 'utf8')]))
writeFileSync(join(out, 'source.json'), JSON.stringify({ build: { commit: 'demo', ...manifest }, files }))
mkdirSync(join(out, 'assets'))
for (const f of readdirSync(join(built, 'assets'))) copyFileSync(join(built, 'assets', f), join(out, 'assets', f))
copyFileSync(join(root, 'packages/vite/core.wasm'), join(out, 'core.wasm'))

await build({
  root: import.meta.dirname,
  configFile: false,
  logLevel: 'warn',
  build: { outDir: out, emptyOutDir: false, target: ['chrome120', 'safari17', 'firefox121'], lib: { entry: join(import.meta.dirname, 'page.ts'), formats: ['es'], fileName: () => 'demo.js' } },
})
const html = readFileSync(join(built, 'index.html.editor'), 'utf8')
const entry = html.match(/assets\/index-[^"]+\.js/)![0]
const style = html.match(/assets\/index-[^"]+\.css/)![0]
writeFileSync(join(out, 'index.html'), readFileSync(join(import.meta.dirname, 'index.html'), 'utf8').replace('%STYLE%', style).replace('%ENTRY%', entry))
