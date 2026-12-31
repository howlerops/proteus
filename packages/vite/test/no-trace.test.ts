// The normal build must be the same, byte for byte, as if this plugin had never been added.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { build, loadConfigFromFile, type Plugin, type PluginOption } from 'vite'

const root = join(import.meta.dirname, '../../../examples/workshop/apps/web')

async function hashes(keep: (p: Plugin) => boolean): Promise<Map<string, string>> {
  const out = mkdtempSync(join(tmpdir(), 'proteus-build-'))
  const loaded = await loadConfigFromFile({ command: 'build', mode: 'production' }, join(root, 'vite.config.ts'))
  const flat = (await Promise.all((loaded!.config.plugins as PluginOption[]).flat(9))).flat(9).filter((p): p is Plugin => !!p && 'name' in p)
  await build({ ...loaded!.config, plugins: flat.filter(keep), root, configFile: false, logLevel: 'error', build: { outDir: out, emptyOutDir: true } })
  const files = readdirSync(out, { recursive: true, withFileTypes: true }).filter((f) => f.isFile())
  const all = new Map(files.map((f) => [join(f.parentPath, f.name).slice(out.length), readFileSync(join(f.parentPath, f.name))]))
  rmSync(out, { recursive: true })
  for (const [name, body] of all) assert.doesNotMatch(body.toString('utf8'), /__LE|__live|data-le|proteus|RefreshReg|live-edit/i, name)
  return new Map([...all].map(([n, b]) => [n, createHash('sha256').update(b).digest('hex')]))
}

test('the normal build has no trace of the editor', async () => {
  const mine = (p: Plugin) => p.name.startsWith('proteus:')
  let seen = 0
  const withPlugin = await hashes((p) => (mine(p) && seen++, true))
  const without = await hashes((p) => !mine(p))
  assert.equal(seen, 2, 'the sample app uses the plugin')
  assert.ok(withPlugin.size > 3)
  assert.deepEqual(withPlugin, without)
})
