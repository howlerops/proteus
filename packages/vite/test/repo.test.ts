// The plugin in other people's repos: what they ignore, what they lack, and what they get wrong.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { test } from 'node:test'
import type { Plugin } from 'vite'
import { live } from '../src/index.ts'
import { app, commit, files, git, has, link, make, sums, write } from './app.ts'

const from = (name: string, file: string) => import(pathToFileURL(join(has(name)[name]!, file)).href)
const tailwind = (await from('@tailwindcss/vite', 'dist/index.mjs')).default as () => Plugin[]
const react = (await from('@vitejs/plugin-react', 'dist/index.js')).default as (o?: object) => Plugin[]
const normal = { mode: 'production', env: { PROTEUS_EDITOR_BUILD: '' } }
const styled = (css: string) => ({ 'src/App.jsx': "import './app.css'\nexport default () => <h1 className=\"p-1\">Hello</h1>\n", 'src/app.css': css })
/** Fails the build, and leaves nothing behind. */
const refused = async (dir: string, why: RegExp, t: Parameters<typeof make>[1] = {}) => {
  await assert.rejects(make(dir, t), why)
  assert.ok(!existsSync(join(dir, 'dist-live-edit')) && !existsSync(join(dir, 'dist-live-edit.manifest.json')), 'nothing was written')
}

test('an editor build beside it changes nothing in the normal build, and Git leaves it alone', async () => {
  const dir = app(styled("@import 'tailwindcss';\n"))
  await make(dir, { ...normal, plugins: [tailwind()] })
  const before = sums(join(dir, 'dist'))
  await make(dir, { ...normal, live: [], plugins: [tailwind()] })
  assert.deepEqual(sums(join(dir, 'dist')), before, 'as without the plugin')
  const { said } = await make(dir, { plugins: [tailwind()] })
  assert.ok(existsSync(join(dir, 'dist-live-edit/index.html.editor')))
  await make(dir, { ...normal, plugins: [tailwind()] })
  assert.deepEqual(sums(join(dir, 'dist')), before)
  // The list of files has to sit outside the folder. Only the repo's own .gitignore can cover it.
  assert.equal(git(dir, 'status', '--short').trim(), '?? dist-live-edit.manifest.json')
  assert.match(said, /Git doesn't ignore dist-live-edit\.manifest\.json\. Add this line to \.gitignore: \*-live-edit\*/)
  writeFileSync(join(dir, '.gitignore'), 'node_modules\ndist\n*-live-edit*\n')
  assert.doesNotMatch((await make(dir, { plugins: [tailwind()] })).said, /gitignore/)
})

test('a build below another folder is covered from the top of it', async () => {
  const dir = app()
  await make(dir, { config: { build: { outDir: 'dist/client' } } })
  assert.ok(existsSync(join(dir, 'dist-live-edit/client.manifest.json')))
  assert.equal(git(dir, 'status', '--short'), '')
})

test('a repo whose own name ends in -live-edit keeps its files, and the check on the folder still counts', async () => {
  const dir = join(app(), 'my-live-edit')
  write(dir, { 'index.html': '<div id="root"></div><script type="module" src="/main.js"></script>', 'main.js': "export const said = 'Hello'\n", '.gitignore': 'dist\n' })
  git(dir, 'init', '-q', '-b', 'main')
  commit(dir)
  await make(dir)
  assert.equal(readFileSync(join(dir, '.gitignore'), 'utf8'), 'dist\n')
  const move: Plugin = { name: 'move', enforce: 'post', config: () => ({ build: { outDir: 'dist' } }) }
  rmSync(join(dir, 'dist-live-edit'), { recursive: true })
  rmSync(join(dir, 'dist-live-edit.manifest.json'))
  await refused(dir, /where the normal build may go/, { plugins: [move] })
})

test('lists the approved styles that the app has CSS for', async () => {
  const words = async (files: Record<string, string>, plugins: Plugin[][] = []) => {
    const { manifest, said } = await make(app(files), { plugins })
    return { classes: manifest.classes, said }
  }
  const tw = await words(styled("@import 'tailwindcss';\n"), [tailwind()])
  assert.ok(tw.classes.includes('text-2xl') && tw.classes.includes('p-0') && tw.classes.includes('rounded-full'))
  assert.ok(!tw.classes.includes('text-muted-foreground'), "without shadcn's colors there is no such rule")
  assert.match(tw.said, /no rule for 3 of the \d+ approved styles.*: text-foreground, text-muted-foreground, text-destructive\./)

  const themed = await words(styled("@import 'tailwindcss';\n@theme { --color-foreground: #111; --color-muted-foreground: #777; --color-destructive: #b00; }\n"), [tailwind()])
  assert.ok(themed.classes.includes('text-destructive'))
  assert.doesNotMatch(themed.said, /no rule/)

  const plain = await words(styled('.text-sm { font-size: 14px }\n.card .text-lg { font-size: 18px }\n'))
  assert.deepEqual(plain.classes, ['text-sm'])

  const none = await words({})
  assert.deepEqual(none.classes, [])
  assert.match(none.said, /no rule for any of the approved styles, so the editor will only offer words/)

  const looks = { looks: [{ name: 'Pad', options: [{ name: 'A', class: 'md:p-[13px]' }, { name: 'B', class: 'w-1/2' }, { name: 'C', class: 'no-such-thing' }] }] }
  assert.deepEqual((await words({ ...styled("@import 'tailwindcss';\n"), 'proteus.json': JSON.stringify(looks) }, [tailwind()])).classes, ['md:p-[13px]', 'w-1/2'])
})

test('says how its core counts', async () => {
  assert.equal((await make(app())).manifest.scan, Number(/pub const SCAN: u32 = (\d+);/.exec(readFileSync(join(import.meta.dirname, '../../../crates/core/src/lib.rs'), 'utf8'))![1]))
})

test('an app that is not at the top of its address is refused', async () => {
  for (const base of ['/app/', './', '', 'https://cdn.example.com/']) await refused(app(), /at the top of its address/, { config: { base } })
})

test('pages in public/ get the name the gate looks for, and source maps are left out', async () => {
  const dir = app({ 'public/silent.html': '<p>Signing in', 'public/help/index.html': '<p>Help', 'public/index.html': '<p>Not this one', 'public/vendor.js.map': '{}', 'public/robots.txt': 'x' })
  const { said } = await make(dir)
  const made = files(join(dir, 'dist-live-edit'))
  assert.equal(made['silent.html.editor'], '<p>Signing in')
  assert.equal(made['help/index.html.editor'], '<p>Help')
  assert.match(made['index.html.editor']!, /__live\/start\.js/, "the app's own page wins, as in the normal build")
  assert.equal(made['robots.txt'], 'x')
  assert.ok(!Object.keys(made).some((f) => /\.(html|map)$/.test(f)))
  assert.match(said, /left out of the editor build.*: vendor\.js\.map\./)
})

test('a page or map that is not the one in public/ still stops the build', async () => {
  const after = (name: string, text: string): Plugin => ({ name: 'after', closeBundle: { order: 'pre', sequential: true, handler() { writeFileSync(join(dir, 'dist-live-edit', name), text) } } })
  let dir = app({ 'public/a.html': 'one', 'public/a.js.map': '{}' })
  await refused(dir, /something wrote a\.html/, { plugins: [after('a.html', 'two')] })
  dir = app({ 'public/a.html': 'one', 'public/a.js.map': '{}' })
  await refused(dir, /something wrote a\.js\.map/, { plugins: [after('a.js.map', '{"sources":["src/App.jsx"]}')] })
  dir = app({ 'public/a.html': 'one' })
  await refused(dir, /something wrote index\.js\.map/, { plugins: [after('index.js.map', '{}')] })
})

test('CommonJS files are left as they are', async () => {
  const dir = app({
    'src/App.jsx': "import one from './one.cjs'\nimport two from './two.js'\nimport { three } from './three.js'\nexport default () => <h1>{one.word}{two.word}{three}</h1>\n",
    'src/one.cjs': "// import nothing, export nothing\nmodule.exports = { word: 'word-one' }\n",
    'src/two.js': "exports.word = 'word-two'\n",
    // Says the words, but is a module.
    'src/three.js': "// not require('x'), nor module.exports\nexport const three = 'word-three'\n",
  })
  const { manifest } = await make(dir)
  assert.deepEqual([...manifest.files].sort(), ['src/App.jsx', 'src/main.jsx', 'src/three.js'])
  const js = Object.entries(files(join(dir, 'dist-live-edit'))).find(([f]) => f.endsWith('.js'))![1]
  for (const w of ['word-one', 'word-two', 'word-three']) assert.ok(js.includes(w), w)
})

test('the manifest says whether the commit describes the build', async () => {
  const dir = app({ '.gitignore': 'node_modules\ndist*\n' })
  const clean = (await make(dir)).manifest
  assert.equal(clean.dirty, false)
  assert.equal(clean.commit, git(dir, 'rev-parse', 'HEAD').trim())
  writeFileSync(join(dir, 'src/App.jsx'), 'export default () => <h1>Changed</h1>\n')
  assert.equal((await make(dir)).manifest.dirty, true)
  git(dir, 'add', '-A')
  assert.equal((await make(dir)).manifest.dirty, true, 'staged is not committed')
  commit(dir)
  const next = (await make(dir)).manifest
  assert.equal(next.dirty, false)
  assert.notEqual(next.commit, clean.commit)
  git(dir, 'checkout', '-q', '--detach')
  assert.equal((await make(dir)).manifest.commit, next.commit)
})

test('no Git, or Git that gives no answer, stops the build', async () => {
  await refused(app({}, { git: 'none' }), /is not inside a Git repository.*No editor build was made/)
  await refused(app(), /Git isn't installed where this build runs/, { env: { PATH: '/nonexistent' } })
  const dir = app()
  rmSync(join(dir, '.git/HEAD'))
  await refused(dir, /Git can't say which one this is: fatal: /)
})

test('a repo with no commit yet can still be tried on this machine', async () => {
  const { manifest, said } = await make(app({}, { git: 'empty' }))
  assert.equal(manifest.commit, '')
  assert.equal(manifest.dirty, true, 'so that the gate refuses to serve it')
  assert.match(said, /no commit yet, so only `proteus-gate local` can use/)
})

test('the switch without the mode says that this is the normal build', async (t) => {
  const warn = t.mock.method(console, 'warn', () => {})
  const dir = app()
  await make(dir, { mode: 'production' })
  assert.equal(warn.mock.callCount(), 1)
  assert.match(String(warn.mock.calls[0]!.arguments[0]), /mode is "production", so this is the normal build.*add --mode live-edit/)
  assert.ok(!existsSync(join(dir, 'dist-live-edit')))
  await make(dir, normal)
  await make(dir)
  assert.equal(warn.mock.callCount(), 1, 'nothing to say otherwise')
})

test('a source that is not there is named, with its option', async () => {
  await refused(app(), /the option "sources" gives packages\/ui\/index\.ts as the source of @x\/ui, and there is no such file/, { live: live({ sources: { '@x/ui': 'packages/ui/index.ts' } }) })
  await refused(app(), /the option "sources"/, { live: live({ sources: { '@x/ui': undefined } } as object) })
})

test('an app opened through a link to its folder is the same app, and one with no source of its own is refused', async () => {
  const dir = app()
  const at = join(dir, '../by-link')
  symlinkSync(dir, at)
  const [real, linked] = [(await make(dir)).manifest, (await make(at)).manifest]
  assert.deepEqual(linked, real)
  assert.ok(real.files.length)
  await refused(app({ 'index.html': '<p>Hello</p>' }), /none of this app's own source was found/)
})

test('a source for a package that the app never imports is a mistake, such as a misspelled name', async () => {
  const use = { 'src/App.jsx': "import { Note } from '@x/ui'\nexport default () => <Note />\n", 'ui/src/index.jsx': 'export const Note = () => <p>Hello</p>\n', 'ui/package.json': '{ "name": "@x/ui", "type": "module", "main": "dist/index.js" }', 'ui/dist/index.js': "export const Note = () => 'built'\n" }
  const dir = app(use)
  link(dir, { '@x/ui': join(dir, 'ui') })
  await refused(dir, /"sources" names @x\/iu, and nothing in this app imports it/, { live: live({ sources: { '@x/iu': 'ui/src/index.jsx' } }) })
  const { manifest } = await make(dir, { live: live({ sources: { '@x/ui': 'ui/src/index.jsx' } }) })
  assert.deepEqual(manifest.files, ['src/main.jsx', 'src/App.jsx', 'ui/src/index.jsx'])
  // Without it the built file is what shows up in the list, which is how the guide tells people to check.
  assert.ok((await make(dir)).manifest.files.includes('ui/dist/index.js'))
})

test('variables that only another mode has are named', async () => {
  const dir = app({ 'src/App.jsx': 'export default () => <p title={import.meta.env.VITE_SHOP}>{import.meta.env.MODE}{import.meta.env.VITE_HERE}</p>\n', '.env': 'VITE_HERE=1\n', '.env.production': 'VITE_SHOP=42\n' })
  const { said } = await make(dir)
  assert.match(said, /reads VITE_SHOP from import\.meta\.env, and this build has no value for it\..*\.env\.live-edit/)
  write(dir, { '.env.live-edit': 'VITE_SHOP=test\n' })
  assert.doesNotMatch((await make(dir)).said, /import\.meta\.env/)
})

test('proteus.json that is broken stops the build, and one in the wrong place is pointed out', async () => {
  await refused(app({ 'proteus.json': '{\n  "words": [\n}\n' }), /proteus\.json can't be used: .* line 3/)
  await refused(app({ 'proteus.json': '{\n  "colour": []\n}\n' }), /proteus\.json can't be used: .*colour.* line 2/)
  const dir = app({ 'web/index.html': '<div id="root"></div><script type="module" src="/main.js"></script>', 'web/main.js': "export const said = 'Hello'\n", 'web/proteus.json': '{ "looks": [] }' })
  assert.match((await make(join(dir, 'web'))).said, /web\/proteus\.json is ignored\. It belongs at the root of the repo, as .*app\/proteus\.json/)
  assert.doesNotMatch((await make(app({ 'proteus.json': '{}' }))).said, /ignored/)
})

test('two apps in one repo each get a build of their own', async () => {
  const one = (word: string) => ({ 'index.html': '<div id="root"></div><script type="module" src="/main.jsx"></script>', 'main.jsx': `import { createRoot } from 'react-dom/client'\nimport { Card } from '../ui/card.jsx'\ncreateRoot(document.getElementById('root')).render(<Card>${word}</Card>)\n` })
  const under = (at: string, all: Record<string, string>) => Object.fromEntries(Object.entries(all).map(([f, t]) => [`${at}/${f}`, t]))
  const dir = app({ ...under('a', one('First')), ...under('b', one('Second')), 'ui/card.jsx': "import { Component } from 'react'\nexport class Card extends Component {\n  render() {\n    return <p>{this.props.children}</p>\n  }\n}\n" })
  const [a, b] = [(await make(join(dir, 'a'))).manifest, (await make(join(dir, 'b'))).manifest]
  assert.deepEqual([a.app, b.app], ['a', 'b'])
  assert.deepEqual(a.files, ['a/main.jsx', 'ui/card.jsx'])
  assert.deepEqual(b.files, ['b/main.jsx', 'ui/card.jsx'])
  assert.notEqual(a.id, b.id)
  assert.deepEqual((await make(join(dir, 'a'))).manifest, a, 'the second app changed nothing in the first')
})

test('the build id follows what the files say', async () => {
  // Each file is only found from the one before it, so every build numbers them alike.
  const dir = app({ 'src/App.jsx': "import { A } from './a.jsx'\nexport default () => <A />\n", 'src/a.jsx': "import { b } from './b.js'\nexport const A = () => <p>{b}</p>\n", 'src/b.js': "export const b = 'one'\n" })
  const same = { files: ['src/main.jsx', 'src/App.jsx', 'src/a.jsx', 'src/b.js'] }
  const id = async () => {
    const { manifest } = await make(dir)
    assert.deepEqual(manifest.files, same.files)
    return manifest.id
  }
  const first = await id()
  assert.equal(await id(), first, 'the same code gives the same id')
  // One file with elements in it, and one without.
  writeFileSync(join(dir, 'src/b.js'), "export const b = 'two'\n")
  const second = await id()
  assert.notEqual(second, first)
  writeFileSync(join(dir, 'src/a.jsx'), "import { b } from './b.js'\nexport const A = () => <p>{b}!</p>\n")
  const third = await id()
  assert.ok(third !== second && third !== first)
})

test('the packed plugin builds an npm app both ways', async () => {
  const dir = app({
    'vite.config.js': "import react from '@vitejs/plugin-react'\nimport { live } from '@howlerops/proteus-vite'\nexport default { plugins: [live(), react()] }\n",
    'plain.config.js': "import react from '@vitejs/plugin-react'\nexport default { plugins: [react()] }\n",
    '.gitignore': 'node_modules\ndist*\n',
  })
  const here = join(import.meta.dirname, '..')
  const put = join(dir, 'node_modules/@howlerops/proteus-vite')
  mkdirSync(put, { recursive: true })
  const tar = JSON.parse(execFileSync('pnpm', ['pack', '--json', '--pack-destination', join(dir, 'node_modules')], { cwd: here, encoding: 'utf8' })) as { filename: string }
  execFileSync('tar', ['-xzf', tar.filename, '-C', put, '--strip-components=1'])
  link(dir, { ...has('vite', '@vitejs/plugin-react'), 'react-refresh': join(here, 'node_modules/react-refresh') })
  const vite = (args: string[], env = {}) => execFileSync(process.execPath, [join(dir, 'node_modules/vite/bin/vite.js'), 'build', '--logLevel', 'warn', ...args], { cwd: dir, encoding: 'utf8', env: { ...process.env, ...env } })
  vite(['--config', 'plain.config.js', '--outDir', 'dist-plain'])
  vite([])
  vite(['--mode', 'live-edit'], { PROTEUS_EDITOR_BUILD: 'yes' })
  assert.deepEqual(sums(join(dir, 'dist')), sums(join(dir, 'dist-plain')))
  const made = files(join(dir, 'dist-live-edit'))
  assert.ok(made['index.html.editor'])
  assert.match(Object.entries(made).find(([f]) => f.endsWith('.js'))![1], /data-le/)
  assert.deepEqual(JSON.parse(readFileSync(join(dir, 'dist-live-edit.manifest.json'), 'utf8')).files, ['src/main.jsx', 'src/App.jsx'])
  // Its options for Babel are gone in this version, so one left over from before must do no harm.
  await make(dir, { plugins: [react({ babel: { plugins: [] } })] })
})
