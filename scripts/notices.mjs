// Writes down the licenses of everything compiled into what Proteus ships: the plugin's core.wasm, and the
// gate. `--check` fails if a file is out of date, or if a license turns up that nobody has looked at.
import { execFileSync } from 'node:child_process'
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

const root = join(import.meta.dirname, '..')
/** Fine to ship under MIT, as long as their texts go along. Anything else is for a person to decide. */
const FINE = new Set(['MIT', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception', 'BSD-3-Clause', 'ISC', 'Zlib', '0BSD', 'Unicode-3.0', 'Unlicense', 'MIT-0', 'BSL-1.0', 'CDLA-Permissive-2.0'])
/** The MIT license without the line that says who holds it. */
const PLAIN = readFileSync(join(root, 'LICENSE'), 'utf8').split('\n').slice(4).join('\n').trim()
const shipped = [
  { from: 'proteus-core', targets: ['wasm32-unknown-unknown'], to: 'packages/vite/THIRD-PARTY-NOTICES.txt', what: 'core.wasm, which is part of this package,' },
  { from: 'proteus-gate', targets: ['x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu', 'aarch64-apple-darwin', 'x86_64-apple-darwin'], to: 'crates/gate/THIRD-PARTY-NOTICES.txt', what: 'The gate' },
]

/** Whether some choice the license leaves open has only parts that are fine. */
function fine(license) {
  const words = license.replaceAll('/', ' OR ').match(/\(|\)|[^\s()]+/g)
  let at = 0
  const one = () => {
    if (words[at] === '(') {
      at++
      const inner = any()
      at++
      return inner
    }
    let name = words[at++]
    if (words[at] === 'WITH') name += ` WITH ${words[(at += 2) - 1]}`
    return FINE.has(name)
  }
  const all = () => {
    let ok = one()
    while (words[at] === 'AND') (at++, (ok = one() && ok))
    return ok
  }
  const any = () => {
    let ok = all()
    while (words[at] === 'OR') (at++, (ok = all() || ok))
    return ok
  }
  return any()
}

function crates(from, target) {
  const all = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--locked', '--filter-platform', target], { cwd: root, encoding: 'utf8', maxBuffer: Infinity, stdio: ['ignore', 'pipe', 'inherit'] }))
  const packages = new Map(all.packages.map((p) => [p.id, p]))
  const nodes = new Map(all.resolve.nodes.map((n) => [n.id, n]))
  const seen = new Set()
  const queue = [all.packages.find((p) => p.name === from).id]
  while (queue.length) {
    const id = queue.pop()
    if (seen.has(id)) continue
    seen.add(id)
    // Tests and build steps aren't shipped. Macros are, in what they write.
    for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) queue.push(d.pkg)
  }
  return [...seen].map((id) => packages.get(id)).filter((p) => p.source)
}

/** The texts a package comes with. Where it offers MIT among others, that one is enough. */
function texts(p) {
  const dir = dirname(p.manifest_path)
  const files = readdirSync(dir, { withFileTypes: true }).filter((f) => f.isFile() && /^(licen[cs]e|copying|notice|unlicense|copyright)/i.test(f.name)).map((f) => f.name).sort()
  const mit = /\bAND\b/.test(p.license) ? [] : files.filter((f) => /mit/i.test(f))
  return (mit.length ? [...mit, ...files.filter((f) => /^notice/i.test(f))] : files).map((f) => readFileSync(join(dir, f), 'utf8').replaceAll('\r\n', '\n').split('\n').map((l) => l.trimEnd()).join('\n').trim())
}

const check = process.argv.includes('--check')
let bad = false
for (const { from, targets, to, what } of shipped) {
  const all = new Map(targets.flatMap((t) => crates(from, t)).map((p) => [`${p.name} ${p.version}`, p]))
  const names = [...all.keys()].sort()
  const odd = names.filter((n) => !all.get(n).license || !fine(all.get(n).license))
  if (odd.length) {
    console.error(`Nobody has said that these licenses are fine to ship:\n${odd.map((n) => `  ${n}: ${all.get(n).license}`).join('\n')}`)
    bad = true
  }
  const by = new Map()
  const without = []
  for (const n of names) {
    const own = texts(all.get(n))
    if (!own.length) without.push(`${n} (${all.get(n).license}), by ${all.get(n).authors.map((a) => a.replace(/\s*<.*?>/, '')).join(', ') || 'its contributors'}`)
    for (const t of own) by.set(t, [...(by.get(t) ?? []), n])
  }
  const line = '-'.repeat(80)
  const text = [
    `${what} contains code from the packages below, under their own licenses.`,
    names.map((n) => `${n} (${all.get(n).license})${all.get(n).repository ? ` ${all.get(n).repository}` : ''}`).join('\n'),
    without.length ? `These come without a license text of their own. Copyright is held by the people named, and the usual text of that license applies:\n${without.join('\n')}\n\nThe MIT License\n\n${PLAIN}` : '',
    from === 'proteus-gate' ? 'The package psl holds the Public Suffix List (https://publicsuffix.org), which is under the Mozilla Public License 2.0 (https://mozilla.org/MPL/2.0/). It is unchanged.' : '',
    ...[...by].map(([t, n]) => `${line}\n${n.join(', ')}\n${line}\n\n${t}`),
  ].filter(Boolean).join('\n\n') + '\n'
  const file = join(root, to)
  if (!check) writeFileSync(file, text)
  else if (!existsSync(file) || readFileSync(file, 'utf8') !== text) {
    console.error(`${to} is out of date. Run: pnpm notices`)
    bad = true
  }
}
process.exit(bad ? 1 : 0)
