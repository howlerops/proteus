// A stand-in for an app's build, for what a build might do that Vite doesn't. The agent leaves a file
// that says what.
import { existsSync, mkdirSync, readFileSync, symlinkSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { getOut } from './tries.ts'

const web = 'examples/workshop/apps/web'
const file = join(web, 'src/features/mode.ts')
const mode = existsSync(file) ? readFileSync(file, 'utf8') : ''
const out = join(web, 'dist')
mkdirSync(out)
let said = 'built'
if (mode.includes('gets out')) said = JSON.stringify(await getOut(process.cwd()))
if (mode.includes('stalls')) await new Promise((ok) => setTimeout(ok, 60_000))
if (mode.includes('links')) symlinkSync('/etc/passwd', join(out, 'people.txt'))
if (mode.includes('links a folder')) symlinkSync('/etc', join(out, 'etc'))
writeFileSync(join(out, 'index.html'), said)
