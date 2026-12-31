// Gets a clean copy of the sample app ready to build, by pointing at the packages already installed
// next door. A real project would run its package manager here.
import { cpSync, mkdirSync, readdirSync, realpathSync, symlinkSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'

const real = join(import.meta.dirname, '../..')
const app = 'examples/workshop'
for (const e of readdirSync(join(real, app), { recursive: true, withFileTypes: true })) {
  if (e.name !== 'node_modules' || e.parentPath.includes('node_modules')) continue
  const from = join(e.parentPath, e.name)
  const to = join(process.cwd(), relative(real, from))
  for (const name of readdirSync(from).filter((n) => !n.startsWith('.')).flatMap((n) => (n.startsWith('@') ? readdirSync(join(from, n)).map((x) => `${n}/${x}`) : [n]))) {
    const at = realpathSync(join(from, name))
    const link = join(to, name)
    mkdirSync(dirname(link), { recursive: true })
    const own = relative(join(real, app), at)
    // The app's own packages come from this copy, so a change to them counts.
    symlinkSync(own.startsWith('..') ? at : relative(dirname(link), join(process.cwd(), app, own)), link)
  }
}
cpSync(join(real, app, 'packages/notices/dist'), join(process.cwd(), app, 'packages/notices/dist'), { recursive: true })
