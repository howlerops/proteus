import { createHash } from 'node:crypto'
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import { join } from 'node:path'

export interface Answer {
  status: number
  headers: http.IncomingHttpHeaders
  text: string
}
export type Send = (url: string, init?: { method?: string; headers?: Record<string, string>; body?: string; via?: number }) => Promise<Answer>

/** Speaks HTTP with nothing added or tidied: no cookie jar, no path clean-up, any header. */
export const send: Send = (url, init = {}) => {
  const [, host, path] = /^http:\/\/([^/]+)(.*)$/s.exec(url)!
  return new Promise((ok, fail) => {
    const req = http.request(
      { host: '127.0.0.1', port: init.via ?? Number(host!.split(':')[1]), path: path || '/', method: init.method ?? 'GET', headers: { host: host!, ...init.headers }, agent: false },
      async (res) => {
        let text = ''
        for await (const c of res) text += c
        ok({ status: res.statusCode!, headers: res.headers, text })
      },
    )
    req.on('error', fail)
    req.end(init.body)
  })
}

export const cookie = (a: Answer): string => (a.headers['set-cookie'] ?? []).map((c) => c.split(';')[0]).join('; ')

const FORM = { 'content-type': 'application/x-www-form-urlencoded' }
/** Signs in the whole way, as a browser does: the link, the gate's own page, and the button on it. */
export async function signIn(ask: Send, at: { app: string; gate: string }, link: string) {
  const token = new URL(link).searchParams.get('token')!
  const own = await ask(`${at.gate}/signin`, { method: 'POST', headers: { ...FORM, origin: at.gate }, body: `token=${token}` })
  const gate = cookie(own)
  const pass = await freshPass(ask, at.gate, gate)
  const into = await ask(`${at.app}/__live/enter`, { method: 'POST', headers: { ...FORM, origin: at.gate }, body: `pass=${pass}` })
  return { token, pass, own, into, gate, app: cookie(into) }
}
export const freshPass = async (ask: Send, gate: string, c: string) => /name="pass" value="([^"]+)"/.exec((await ask(`${gate}/`, { headers: { accept: 'text/html', cookie: c } })).text)?.[1]

/** Changes someone's sessions on disk, to move their clocks. */
export function ageSessions(data: string, email: string, change: (s: { ends: number; idle: number; turned: number; door: string }) => void) {
  const dir = join(data, 'sessions')
  for (const f of readdirSync(dir)) {
    const s = JSON.parse(readFileSync(join(dir, f), 'utf8'))
    if (s.email !== email) continue
    change(s)
    writeFileSync(join(dir, f), JSON.stringify(s))
  }
}

/** The file with someone's list. It goes by who they are on the list now, not by the address alone. */
export function listOf(data: string, email: string) {
  const all = JSON.parse(readFileSync(join(data, 'people.json'), 'utf8')) as { email: string; since: string }[]
  const { since } = all.find((p) => p.email === email)!
  return join(data, 'lists', `${createHash('sha256').update(`${email}\n${since}`).digest('base64url')}.json`)
}
