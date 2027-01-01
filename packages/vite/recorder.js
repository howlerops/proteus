// Keeps the last things that happened on the page, in this page's memory and nowhere else, for someone who
// wants to report an error. Only runs when the gate says so. What may leave the page is up to the toolbar.

/** How many things are kept, and how much of each. */
const MOST = 120
const TEXT = 2000
const BODY = 1024 * 1024
/** Errors that mean nothing, or that aren't the app's. */
const NOISE = /^ResizeObserver loop|^Script error\.?$/
const FOREIGN = /(chrome|moz|safari-web)-extension:|\/__live\//

const plain = (v) => {
  const p = Object.getPrototypeOf(v)
  return p === null || p === Object.prototype || Object.getPrototypeOf(p) === null
}
/** What kind of value something is, and whether it's empty, which is what errors are mostly about. Never the value. */
function kind(v) {
  if (v === null || v === undefined || Number.isNaN(v)) return String(v)
  if (v === '' || v === 0) return JSON.stringify(v)
  if (typeof v !== 'object') return typeof v
  return Object.prototype.toString.call(v).slice(8, -1)
}
/** The kinds of all these values as one, such as `{id: string, customer: {name: string} | null}`. */
function kinds(all, deep, room) {
  const [out, lists, objects] = [new Set(), [], []]
  for (const v of all) {
    if (--room.left < 0) return '…'
    if (Array.isArray(v)) lists.push(v)
    else if (v && typeof v === 'object' && plain(v)) objects.push(v)
    else out.add(kind(v))
  }
  if (lists.length) {
    const sizes = lists.map((l) => l.length)
    const [few, many] = [Math.min(...sizes), Math.max(...sizes)]
    out.add(many ? `[${few === many ? many : `${few} to ${many}`} × ${deep ? kinds(lists.flatMap((l) => l.slice(0, 500)), deep - 1, room) : '…'}]` : '[]')
  }
  if (objects.length) {
    const keys = [...new Set(objects.flatMap((o) => Object.keys(o)))]
    const of = (k) => objects.filter((o) => k in o).map((o) => { try { return o[k] } catch { return undefined } })
    if (!keys.length) out.add('{}')
    else if (!deep) out.add('{…}')
    // Kept by something else than a name, such as an id, which is a value too.
    else if (keys.length > 60) out.add(`{${keys.length} keys: ${kinds(keys.flatMap(of), deep - 1, room)}}`)
    else out.add(`{${keys.map((k) => `${/^[\w$]+$/.test(k) ? k : '…'}${of(k).length < objects.length ? '?' : ''}: ${kinds(of(k), deep - 1, room)}`).join(', ')}}`)
  }
  return [...out].join(' | ')
}
export const shape = (v) => shapes([v])
/** Of several values, as one. */
export const shapes = (all) => kinds(all, 7, { left: 4000 })

const cut = (s) => (s.length > TEXT ? `${s.slice(0, TEXT)}…` : s)
const told = (e) => ({ name: String(e.name), message: cut(String(e.message)), stack: cut(String(e.stack ?? '')) })

/**
 * `place` gives the marks of an element. `about` says what is known of the components with these names.
 * `owners` gives the components that made the one React is working on, as a stack.
 */
export function record({ place, about, owners }) {
  const all = []
  const seen = new WeakSet()
  const listeners = new Set()
  const self = {
    shape,
    /** Off while the page is being edited: presses then are not for the app. */
    presses: true,
    all: () => [...all],
    /** Hears of each thing that went wrong. */
    on: (f) => void listeners.add(f),
  }
  const add = (what) => {
    const e = { at: performance.now(), route: location.pathname, ...what }
    all.push(e)
    if (all.length > MOST) all.shift()
    return e
  }
  /** Nothing in here may ever get in the app's way. */
  const quietly = (f) => {
    try {
      return f()
    } catch {}
  }
  const wrong = (e) => {
    for (const f of listeners) quietly(() => f(e))
  }

  const broke = (error, how, said = '') => {
    const e = error instanceof Error || (error && typeof error === 'object' && 'message' in error) ? error : { name: 'Error', message: typeof error === 'string' ? error : shape(error) }
    if (typeof error === 'object' && error) {
      if (seen.has(error)) return
      seen.add(error)
    }
    const one = told(e)
    // Something that was stopped on purpose, such as a request nobody needs any more.
    if (one.name === 'AbortError' || one.name === 'CancelledError' || NOISE.test(one.message) || FOREIGN.test(one.stack)) return
    const made = quietly(owners) ?? ''
    const names = [/<([\w$.]+)> component/.exec(said)?.[1], ...[...`${one.stack}\n${made}`.matchAll(/^\s*(?:at (?:async |new )?)?([\w$.]+)(?: \(|@)/gm)].map((m) => m[1])].filter(Boolean)
    const cause = e.cause instanceof Error ? told(e.cause) : undefined
    wrong(add({ kind: 'error', how, error: one, cause, parts: quietly(() => about([...new Set(names)])) ?? [] }))
  }
  addEventListener('error', (e) => {
    // A picture that doesn't load has no message, and is the page's own business.
    if (e instanceof ErrorEvent) quietly(() => broke(e.error ?? e.message, 'not caught'))
  })
  addEventListener('unhandledrejection', (e) => quietly(() => broke(e.reason, 'not caught, in something that was waited for')))

  for (const level of ['debug', 'log', 'info', 'warn', 'error']) {
    const real = console[level]
    console[level] = function (...args) {
      quietly(() => {
        const error = level === 'error' && args.find((a) => a instanceof Error)
        const words = args.filter((a) => a !== error).map((a) => (typeof a === 'string' ? cut(a) : a instanceof Error ? `${a.name}: ${cut(a.message)}` : shape(a)))
        if (error) broke(error, 'caught, and logged', words.join(' '))
        else add({ kind: 'log', level, text: cut(words.join(' ')) })
      })
      return real.apply(this, args)
    }
  }

  // ---- what people do ----

  const ours = (e) => e.composedPath().some((n) => n.localName === 'live-edit')
  const did = (what) => (e) => quietly(() => {
    const el = e.composedPath()[0]
    if (self.presses && !ours(e) && el instanceof Element) add({ kind: 'did', what, tag: (el.closest('a, button, input, select, textarea, label, [role]') ?? el).localName, mark: place(el)[0] })
  })
  addEventListener('click', did('pressed'), true)
  addEventListener('change', did('filled in'), true)
  addEventListener('submit', did('sent the form'), true)
  let route = location.pathname
  const moved = () => {
    if (location.pathname !== route) add({ kind: 'went', to: (route = location.pathname) })
  }
  for (const how of ['pushState', 'replaceState']) {
    const real = history[how]
    history[how] = function () {
      const out = real.apply(this, arguments)
      quietly(moved)
      return out
    }
  }
  addEventListener('popstate', () => quietly(moved))

  // ---- what the app asks servers for ----

  /** Notes a request. Gives a way to say how it ended. */
  const asks = (method, url, body) => {
    const to = new URL(url, location.href)
    // Scripts are only read by the toolbar, to know the app's own words.
    if (to.pathname.startsWith('/__live/') || /\.m?js$/.test(to.pathname) || !/^https?:$/.test(to.protocol)) return
    const e = add({ kind: 'asked', method: String(method).toUpperCase(), to, body: typeof body === 'string' && body.length < BODY ? body : undefined })
    return (end) => {
      Object.assign(e, end, { took: performance.now() - e.at })
      e.bad = e.failed || e.status >= 500 || (!!e.answer && /"errors"\s*:\s*\[\s*\{/.test(e.answer))
      if (e.bad) wrong(e)
    }
  }
  const json = (type) => /[/+]json\b/.test(type ?? '')
  const real = globalThis.fetch
  globalThis.fetch = function (input, init) {
    const asked = quietly(() => {
      const r = input instanceof Request ? input : undefined
      return asks(init?.method ?? r?.method ?? 'GET', r?.url ?? String(input), init?.body)
    })
    const out = real.apply(this, arguments)
    // Ours is the first to hear, so the answer can still be copied.
    if (asked)
      out.then(
        (res) => {
          const end = { status: res.status }
          if (!json(res.headers.get('content-type')) || Number(res.headers.get('content-length')) > BODY) return asked(end)
          return res.clone().text().then((answer) => asked({ ...end, answer: answer.length < BODY ? answer : undefined }), () => asked(end))
        },
        (e) => asked({ failed: e?.name !== 'AbortError' }),
      ).catch(() => {})
    return out
  }
  const opened = new WeakMap()
  const { open, send } = XMLHttpRequest.prototype
  XMLHttpRequest.prototype.open = function (method, url) {
    opened.set(this, [method, String(url)])
    return open.apply(this, arguments)
  }
  XMLHttpRequest.prototype.send = function (body) {
    quietly(() => {
      const asked = opened.has(this) && asks(...opened.get(this), body)
      if (!asked) return
      let stopped = false
      this.addEventListener('abort', () => (stopped = true))
      this.addEventListener('loadend', () => quietly(() => {
        const text = json(this.getResponseHeader('content-type')) && (this.responseType === '' || this.responseType === 'text') ? this.responseText : this.responseType === 'json' ? JSON.stringify(this.response) : undefined
        asked({ status: this.status || undefined, failed: !this.status && !stopped, answer: text && text.length < BODY ? text : undefined })
      }))
    })
    return send.apply(this, arguments)
  }
  return self
}
