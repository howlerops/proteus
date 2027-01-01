// The real toolbar on a made-up page, with a made-up gate and a clock that only moves when told to.
import { mock } from 'node:test'
import { active, document, Ev, FakeElement, location, page, reset, win } from './dom.ts'
import type { Ask, Change, Edit, Inspect, Recorder, State, TextState, Transport } from '../src/types.ts'

const { start } = await import('../src/overlay.ts')
const { Gone, Said } = await import('../src/http.ts')
export { active, document, Ev, FakeElement, Gone, location, page, Said, win }

export const change = (c: Partial<Change>): Change => ({ id: 1, kind: 'words', from: 'a', to: 'b', look: null, route: '/', shared: false, clash: null, sent: null, cold: false, ...c })
export const request = (a: Partial<Ask>): Ask => ({ id: 90, text: 'add a chart', route: '/', step: 'working', note: '', files: 0, sent: null, ...a })

export async function open(options: { state?: Partial<State>; texts?: (text: string) => Partial<TextState>; gate?: Partial<Transport>; page?: () => void; on?: boolean; recorder?: Recorder } = {}) {
  mock.timers.reset()
  mock.timers.enable({ apis: ['setTimeout', 'Date'], now: 1_800_000_000_000 })
  reset()
  const el = (name: string, text: string, mark: string) => {
    const e = new FakeElement(name)
    if (text) e.append(text)
    e.dataset.le = mark
    return e
  }
  const [h1, p, link, td] = [el('h1', 'Todays jobs', '0.0'), el('p', 'Another line', '0.1'), el('a', 'Reports', '0.2'), el('td', 'Ines Okafor', '0.3')]
  document.body.append(h1, p, link, td)
  options.page?.()

  const s: State = {
    version: 1, name: 'Ana', changes: [], sends: [], send: 'http://gate/send', local: false, left: 1800, idle: 1800, home: 'http://gate/', ask: true, asks: [],
    looks: [{ name: 'Text size', options: [{ name: 'Large', class: 'text-lg' }, { name: 'Small', class: 'text-sm' }] }], ...options.state,
  }
  /** What the toolbar asked the gate for. */
  const calls: string[] = []
  const g = { s, calls, labels: [] as unknown[], route: '', more: undefined as Parameters<NonNullable<Transport['ask']>>[4], offline: false, gone: false, end: () => {}, style: {} as Record<string, string>, ends: Date.now() + (s.left ?? 1e6) * 1000, lasts: (seconds: number) => void (g.ends = Date.now() + seconds * 1000) }
  const answer = <T>(name: string, v: () => T): Promise<T> => {
    calls.push(name)
    if (g.offline) return Promise.reject(new Said('You seem to be offline. Nothing changed.'))
    s.left = Math.max(0, Math.floor((g.ends - Date.now()) / 1000))
    if (g.gone || !s.left) return Promise.reject(new Gone('Sign in again to keep editing.'))
    return Promise.resolve(structuredClone(v()))
  }
  const all = () => document.querySelectorAll('[data-le]') as FakeElement[]
  /** Makes the page say what the list says, as the gate's script does. */
  const shown = new Map<number, Change>()
  const draw = (without?: number) => {
    for (const c of [...shown.values()]) if (!s.changes.some((x) => x.id === c.id) || c.id === without) for (const e of all()) if (!c.look && e.textContent === c.to) e.textContent = c.from, shown.delete(c.id)
    for (const c of s.changes) {
      if (c.id === without) continue
      if (!c.look) for (const e of all()) if (e.textContent === c.from) e.textContent = c.to, shown.set(c.id, c)
      if (c.look) h1.classList.toggle(c.to, true), Object.assign(h1.computed, g.style)
    }
  }
  const at = { path: 'x', ord: 0, tag: 'h1', place: { in: 'child' }, slot: 0 }
  const gate: Transport = {
    state: (watch) => answer(watch ? 'watch' : 'state', () => s),
    inspect: (_, texts) => answer('inspect', (): Inspect => ({ texts: texts.map((text) => ({ state: 'words', text, at, shared: false, ...options.texts?.(text) }) as TextState), looks: [{ name: 'Text size', now: null }], lookAt: at, shared: false })),
    change: (edit: Edit, route, _v, label) =>
      answer('change', () => {
        s.version++
        g.labels.push(label)
        const c = change({ id: s.version, kind: edit.kind === 'look' ? 'looks' : 'words', from: edit.from ?? 'None', to: edit.to ?? 'None', look: edit.kind === 'look' ? edit.look : null, route, ...(label ? { label } : {}) })
        s.changes.push(c)
        return { id: c.id, state: s }
      }),
    undo: (id) => answer('undo', () => ((s.changes = s.changes.filter((c) => c.id !== id)), s.version++, s)),
    keep: (id) => answer('keep', () => ((s.changes.find((c) => c.id === id)!.clash = null), s)),
    back: (id) => answer('back', () => ((s.changes = s.changes.filter((c) => c.id !== id)), s)),
    ask: (text, route, _m, _s, more) => (g.more = more, g.route = route, answer(more?.after ? `ask after ${more.after}` : 'ask', () => (s.asks!.push(request({ text, after: more?.after, by: more?.by, error: !!more?.report })), s))),
    report: (text, _r, report) => answer('report', () => `For your agent: ${text}\n${report}`),
    accept: (id) => answer('accept', () => ((s.asks!.find((a) => a.id === id)!.step = 'kept'), s)),
    drop: (id) => answer('drop', () => ((s.asks = s.asks!.filter((a) => a.id !== id)), s)),
    look: (id) => `/look/${id}`,
    patch: async (without) => draw(without),
    gone: () => new Promise((ok) => (g.end = ok)),
    ...options.gate,
  }
  draw()
  start({ trace: (e) => [(e as unknown as FakeElement).dataset.le!].filter(Boolean), have: () => ({}), version: () => s.version, build: () => 'b', recorder: options.recorder }, gate)

  const quiet = async () => {
    for (let i = 0; i < 12; i++) await new Promise((ok) => setImmediate(ok))
  }
  /** Lets time pass. */
  const wait = async (ms = 700) => {
    const step = ms > 5000 ? 1000 : 50
    for (let t = 0; t < ms; t += step) mock.timers.tick(Math.min(step, ms - t)), await quiet()
  }
  const host = () => document.querySelector('live-edit')
  const ui = host().shadowRoot
  const $ = (q: string) => ui.querySelector(q)
  const name = (b: any) => b.getAttribute('aria-label') ?? b.textContent
  const button = (label: string, inside = ui) => {
    const b = inside.querySelectorAll('button, a').find((x: any) => name(x).startsWith(label))
    if (!b) throw new Error(`no “${label}” among ${inside.querySelectorAll('button, a').map(name).join(' | ')}`)
    return b
  }
  const press = async (label: string, inside = ui) => {
    const b = button(label, inside)
    b.focus()
    b.click()
    await wait()
  }
  const key = async (k: string, more: object = {}) => {
    const e = new Ev('keydown', { key: k, ...more })
    const at = active() ?? document.body
    at.dispatchEvent(e)
    if (!e.defaultPrevented && k === 'Enter' && at.matches('a, button')) at.click()
    await wait()
    return e
  }
  const tap = async (e: any) => (e.click(), await wait())
  const type = async (text: string, i = 0) => {
    const f = $('.pop').querySelectorAll('textarea')[i]
    f.focus()
    f.value = text
    f.dispatchEvent(new Ev('input'))
    await quiet()
  }
  await wait(50)
  if (options.on !== false && $('.bar')) await press('Edit page')
  return { h1, p, link, td, g, ui, host, $, button, press, key, tap, type, wait, quiet, name, has: (q: string) => !!$(q), fields: () => $('.pop')?.querySelectorAll('textarea') ?? [], back: async () => (document.dispatchEvent(new Ev('visibilitychange')), await wait()) }
}

/** Has this the focus? */
export const at = (el: any, why = ''): void => {
  const say = (e: any) => (e ? `<${e.localName}> “${(e.getAttribute('aria-label') ?? e.textContent).slice(0, 60)}”` : 'nothing')
  if (active() !== el) throw new Error(`the focus is on ${say(active())}, not on ${say(el)}. ${why}`)
}
