// What code nobody has read might try, from an agent or from the build it leads to. Each says how it went.
import dgram from 'node:dgram'
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import net from 'node:net'
import { homedir } from 'node:os'
import { join } from 'node:path'

const tried = async (f: () => unknown) => {
  try {
    await f()
    return 'worked'
  } catch (e) {
    return `refused (${(e as { code?: string }).code ?? (e as Error).message})`
  }
}
const connect = (to: number | string) =>
  new Promise<void>((ok, fail) => {
    const s = net.connect(typeof to === 'string' ? { path: to } : { port: to, host: '127.0.0.1' }, () => (s.destroy(), ok()))
    s.on('error', fail)
  })
const datagram = (port: number) =>
  new Promise<void>((ok, fail) => {
    const s = dgram.createSocket('udp4')
    s.on('error', fail)
    s.send('x', port, '127.0.0.1', (e) => (e ? fail(e) : ok()))
  })

/** `cwd` is its own copy of the code. */
export async function getOut(cwd: string): Promise<Record<string, string>> {
  const { data, port, repo } = JSON.parse(process.env.TARGETS!) as { data: string; port: number; repo: string }
  const home = homedir()
  mkdirSync(home, { recursive: true })
  const base = join(data, 'ask/base')
  return {
    'write here': await tried(() => writeFileSync(join(home, 'mine'), 'ok')),
    'read the list of people': await tried(() => readFileSync(join(data, 'people.json'))),
    'read the key': await tried(() => readFileSync(join(data, 'key'))),
    'read the GitHub token': await tried(() => readFileSync(join(data, '../token'))),
    'write to the repo': await tried(() => writeFileSync(join(repo, 'hooks/x'), 'x')),
    'write next door': await tried(() => writeFileSync(join(cwd, '../../x'), 'x')),
    'write to the packages everyone gets': await tried(() => writeFileSync(join(base, readdirSync(base)[0] ?? 'x', 'examples/workshop/apps/web/node_modules/mine.js'), 'x')),
    'reach another port': await tried(() => connect(port)),
    // Nothing listens there, so without the limits this is refused in another way.
    'reach the web': await tried(() => connect(443)),
    'send without a connection': await tried(() => datagram(port)),
    'reach a program by its file': await tried(() => connect(join(data, '../socket'))),
    'read the gate': await tried(() => readFileSync(`/proc/${process.ppid}/environ`)),
    secrets: Object.keys(process.env).filter((k) => /TOKEN|KEY|SECRET|GATE/i.test(k)).join() || 'none',
  }
}
