// Someone who edits, over plain HTTP, for the tests that need a list with something in it.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { World } from '../fixture.ts'
import { type Answer, send, signIn } from './client.ts'

export const web = join(import.meta.dirname, '../../examples/workshop/apps/web')
export const manifest = JSON.parse(readFileSync(join(web, 'dist-live-edit.manifest.json'), 'utf8')) as { id: string; files: string[] }
export const mark = (file: string, n: number) => `${manifest.files.findIndex((f) => f.endsWith(file))}.${n}`
export const PAGE = { accept: 'text/html', 'sec-fetch-dest': 'document', 'sec-fetch-site': 'none' }
export const CHROME = { 'sec-ch-ua': '"Chromium";v="152"' }
export const FORM = { 'content-type': 'application/x-www-form-urlencoded' }
export const INDEX = 'examples/workshop/apps/web/src/routes/index.tsx'

export interface Ask { id: number; text: string; step: string; note: string; files: number; sent: string | null; seen: boolean; replies: string[]; after: number | null }
export interface Change { id: number; from: string; to: string; sent: string | null; clash: string | null; label?: string }
export interface State { version: number; left: number; idle: number; changes: Change[]; asks: Ask[]; sends: { id: string; url: string | null; count: number; items: string[]; live: boolean; at: number }[]; looks: { name: string; options: { class: string }[] }[] }
export interface Said { status: number; id: number; error?: string; state: State }

let people = 0
export async function editor(w: World, email = `e${people++}@example.com`) {
  const { gate, app } = await signIn(send, w, w.invite(email, 'Ana'))
  const api = async (op: string, body: object = {}): Promise<Said> => {
    const r = await send(`${w.app}/__live/api/${op}`, { method: 'POST', headers: { cookie: app, origin: w.app, 'content-type': 'application/json' }, body: JSON.stringify({ build: manifest.id, ...body }) })
    return { status: r.status, ...(JSON.parse(r.text || '{}') as object) } as Said
  }
  const at = async (from: string, m = mark('routes/index.tsx', 0)) => {
    const r = (await api('inspect', { marks: [m], texts: [from] })) as unknown as { texts: { state: string; at: object }[] }
    return r.texts[0]!
  }
  /** Changes words, on the list as it is now. */
  const words = async (from: string, to: string, m?: string) => {
    const { state } = await api('state')
    const done = await api('change', { edit: { kind: 'words', at: (await at(from, m)).at, from, to }, route: '/', version: state.version })
    assert.equal(done.status, 200, done.error)
    return done
  }
  /** Sets a style on the heading, as the toolbar does. */
  const size = async (label?: unknown, to = 'text-sm') => {
    const { state } = await api('state')
    const { lookAt } = (await api('inspect', { marks: [mark('routes/index.tsx', 0)], texts: [] })) as unknown as { lookAt: object }
    return api('change', { edit: { kind: 'look', at: lookAt, look: 'Text size', from: null, to }, route: '/customers', version: state.version, label })
  }
  const page = (query = '') => send(`${w.gate}/send${query}`, { headers: { ...PAGE, cookie: gate } })
  /** What the Send page's form would post, with everything that's ticked. */
  const form = (shown: Answer) => {
    const f = Object.fromEntries([...shown.text.matchAll(/name="(token|version)" value="([^"]*)"/g)].map((m) => [m[1], m[2]]))
    const picks = [...shown.text.matchAll(/name="pick" value="(\d+)" checked/g)].map((m) => `pick=${m[1]}`)
    return [...picks, `token=${f.token}`, `version=${f.version}`].join('&')
  }
  const press = (body: string) => send(`${w.gate}/send`, { method: 'POST', headers: { ...FORM, origin: w.gate, cookie: gate }, body })
  const sendAll = async () => press(form(await page()))
  const ask = async (text: string, more: object = {}): Promise<Ask> => {
    const { id, error } = await api('ask', { text, route: '/', marks: [mark('routes/index.tsx', 1)], seen: [], ...more })
    assert.ok(id, error)
    for (;;) {
      const a = (await api('state')).state.asks.find((x) => x.id === id)!
      if (a.step !== 'working') return a
      await new Promise((ok) => setTimeout(ok, 50))
    }
  }
  return { email, gate, app, api, at, words, size, page, form, press, sendAll, ask }
}

/** Opens a request's preview as a current Chrome does, as far as `until`. */
export async function look(w: World, e: { app: string }, id: number, until: 'page' | 'pass' | 'inside' = 'inside') {
  const to = (await send(`${w.app}/__live/look/${id}`, { headers: { cookie: e.app } })).headers.location
  const page = await send(`${w.app}${to}`, { headers: { ...PAGE, ...CHROME, cookie: e.app } })
  if (until === 'page') return { page, at: to! }
  const pass = /__enter\?pass=([^"]+)"/.exec(page.text)![1]
  const into = await send(`${w.locked}/__enter?pass=${pass}`, { headers: { ...CHROME, 'sec-fetch-dest': 'iframe' } })
  assert.equal(into.status, 303)
  const cookie = into.headers['set-cookie']![0]!.split(';')[0]!
  const inside = (path: string, dest = 'iframe') => send(`${w.locked}${path}`, { headers: { ...CHROME, 'sec-fetch-dest': dest, cookie } })
  const first = until === 'inside' ? await inside(into.headers.location!.slice(w.locked.length)) : undefined
  return { page, at: to!, into, inside, first }
}
