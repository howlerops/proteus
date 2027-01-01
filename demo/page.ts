import { start } from '../packages/overlay/src/overlay.ts'
import type { Ask, Edit, Inspect, Runtime, State, Transport } from '../packages/overlay/src/types.ts'

const SAVED = 'proteus-demo'
const $ = (id: string) => document.getElementById(id)!
const file = (name: string) => new URL(name, import.meta.url).href

// The sample app's API, answered here. Made-up people.
const people = [['c1', 'Ines Okafor', '555-0142', 'Leaves the lock on'], ['c2', 'Tom Vasquez', '555-0178', null], ['c3', 'Priya Lind', '555-0113', 'Prefers mornings'], ['c4', 'Marek Dunn', '555-0126', null]] as const
const work = [['Touring bike', 'New chain', 'Friday', 0], ['City bike', 'Brakes', 'Monday', 3], ['Cargo bike', 'Service', 'Today', 0], ['Road bike', 'Wheel', 'Wednesday', 1]] as const
const answers = {
  jobs: work.map(([bike, job, due, daysLate], i) => ({ id: `j${i}`, bike, work: job, due, daysLate, customer: { id: people[i]![0], name: people[i]![1] } as object | null })),
  customers: people.map(([id, name, phone, note]) => ({ id, name, phone, note })),
}
/** Who could be asked, if this were a real setup. */
const harnesses = [['teumi', 'Teumi'], ['claude', 'Claude Code'], ['codex', 'Codex'], ['omp', 'oh-my-pi']].map(([id, name]) => ({ id: id!, name: name! }))
const realFetch = globalThis.fetch.bind(globalThis)
globalThis.fetch = async (input, init) => {
  if (String(input) !== '/graphql') return realFetch(input, init)
  const query = String(JSON.parse(String(init?.body)).query)
  return Response.json({ data: query.includes('customers {') ? { customers: answers.customers } : { jobs: answers.jobs } })
}

interface Core {
  memory: WebAssembly.Memory
  alloc(n: number): number
  free(p: number, n: number): void
  call(p: number, n: number): number
}
async function core() {
  const bytes = await (await realFetch(file('./core.wasm'))).arrayBuffer()
  const module = await WebAssembly.compile(bytes)
  const imports: WebAssembly.Imports = {}
  for (const i of WebAssembly.Module.imports(module)) (imports[i.module] ??= {})[i.name] = () => {}
  const w = (await WebAssembly.instantiate(module, imports)).exports as unknown as Core
  return <T>(op: object): T => {
    const input = new TextEncoder().encode(JSON.stringify(op))
    const p = w.alloc(input.length)
    new Uint8Array(w.memory.buffer, p, input.length).set(input)
    const out = w.call(p, input.length)
    const n = new DataView(w.memory.buffer).getUint32(out, true)
    const answer = JSON.parse(new TextDecoder().decode(new Uint8Array(w.memory.buffer, out + 4, n))) as { ok?: T; error?: string }
    w.free(out, n + 4)
    if (answer.error) throw new Error(`${answer.error[0]!.toUpperCase()}${answer.error.slice(1)}.`)
    return answer.ok as T
  }
}

const run = (code: string) => {
  const s = document.createElement('script')
  s.textContent = code
  document.head.append(s)
  s.remove()
}

async function main() {
  const [call, source] = await Promise.all([core(), realFetch(file('./source.json')).then((r) => r.json() as Promise<{ build: object; files: Record<string, string> }>)])
  let set: object | undefined
  try {
    set = JSON.parse(localStorage.getItem(SAVED) ?? 'null') ?? undefined
  } catch {}
  const open = (s?: object) => call({ op: 'open', demo: { ...source, set: s ?? { base: 'demo', version: 0, next: 1, changes: [] } } })
  try {
    open(set)
    call({ op: 'state' })
  } catch {
    open()
  }
  let asks: Ask[] = []
  const state = (): State => {
    const s = call<State & { set: object }>({ op: 'state' })
    try {
      localStorage.setItem(SAVED, JSON.stringify(s.set))
    } catch {}
    return { ...s, name: 'You', sends: [], send: null, local: false, ask: true, asks, harnesses, errors: true }
  }
  const script = (without?: number) => run(call<{ code: string }>({ op: 'script', have: runtime()?.have() ?? {}, without: without ?? null }).code)
  const runtime = () => (globalThis as { __LE__?: Runtime }).__LE__
  // As the gate does where recording errors is switched on.
  run('globalThis.__LER__=true')
  run(call<string>({ op: 'start' }))
  script()
  await import(/* @vite-ignore */ file(document.querySelector<HTMLScriptElement>('script[data-app]')!.dataset.app!))

  const gate: Transport = {
    state: async () => state(),
    inspect: async (marks, texts) => call<Inspect>({ op: 'inspect', tap: { marks, texts } }),
    change: async (edit: Edit, route: string, _version: number, label?: string) => ({ id: call<number | null>({ op: 'add', edit, route, label }), state: state() }),
    undo: async (id) => (call({ op: 'undo', id }), state()),
    keep: async () => state(),
    patch: async (without) => script(without),
    ask: async (text, route, _marks, _seen, more) => {
      asks = [{ id: 1, text, route, step: 'failed', note: 'This is a demo, so no AI was asked. In a real setup you’d try the result here and add it to your changes.', files: 0, sent: null, by: more?.by, error: !!more?.report }]
      return state()
    },
    drop: async () => ((asks = []), state()),
    report: async (text, _route, report) => `Something went wrong in this web app while someone was using it. Find the cause in this repo and fix it.\n\n${text}\n\n${report}\n`,
    send: (ids) => pullRequest(source.files, call<Record<string, string>>({ op: 'files', pick: ids })),
  }
  start(runtime()!, gate)
  $('note').textContent = 'Sample app with made-up data. Nothing leaves this page.'
  $('reset').hidden = $('break').hidden = false
  // One bike has nobody it belongs to, which the app never thought of.
  $('break').onclick = () => {
    answers.jobs[1]!.customer = null
    // The app asks for its data again when someone comes back to it.
    window.dispatchEvent(new Event('visibilitychange'))
  }
  $('reset').onclick = () => {
    try {
      localStorage.removeItem(SAVED)
    } catch {}
    location.reload()
  }
}

/** In place of a real pull request: the lines a developer would be asked to check. */
function pullRequest(before: Record<string, string>, after: Record<string, string>) {
  document.querySelector('#request')?.remove()
  const box = document.createElement('dialog')
  box.id = 'request'
  box.setAttribute('aria-labelledby', 'request-title')
  const title = document.createElement('h2')
  title.id = 'request-title'
  title.textContent = 'What a developer would check'
  const intro = document.createElement('p')
  intro.textContent = 'With a repo connected, this opens as a pull request. Here nothing is sent.'
  box.append(title, intro)
  for (const [path, text] of Object.entries(after)) {
    const name = document.createElement('p')
      name.textContent = path.split('/').slice(-3).join('/')
    const pre = document.createElement('pre')
      const [a, b] = [before[path]!.split('\n'), text.split('\n')]
    pre.textContent = a.flatMap((line, i) => (line === b[i] ? [] : [`- ${line.trim()}`, `+ ${b[i]?.trim()}`])).join('\n')
    box.append(name, pre)
  }
  const close = document.createElement('button')
  close.textContent = 'Back to editing'
  close.onclick = () => box.remove()
  box.append(close)
  document.body.append(box)
  box.showModal()
}

main().catch((e: unknown) => {
  console.error(e)
  $('note').textContent = `The demo couldn't start in this browser. (${e instanceof Error ? e.message : 'unknown'})`
})
