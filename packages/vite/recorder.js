// Keeps the last things that happened on the page, in this page's memory and nowhere else, for someone who
// wants to report an error. Only runs when the gate says so. What may leave the page is up to the toolbar.

/** How many things are kept, and how much of each. */
const MOST = 120
const TEXT = 2000
const BODY = 1024 * 1024
/** How long an answer may take to arrive before it's no longer read along, in ms. */
const WAIT = 10_000
/** Errors that mean nothing, or that aren't the app's. */
const NOISE = /^ResizeObserver loop|^Script error\.?$|^%cDownload the React DevTools/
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
    if (--room.left < 0) break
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
    objects.length = Math.min(objects.length, 500)
    const keys = [...new Set(objects.flatMap((o) => Object.keys(o).slice(0, 500)))]
    const of = (k) => objects.filter((o) => k in o).map((o) => { try { return o[k] } catch { return undefined } })
    if (!keys.length) out.add('{}')
    else if (!deep) out.add('{…}')
    // Kept by something else than a name, such as an id, which is a value too.
    else if (keys.length > 60) out.add(`{${keys.length} keys: ${kinds(keys.slice(0, 500).flatMap((k) => of(k).slice(0, 3)), deep - 1, room)}}`)
    else out.add(`{${keys.map((k) => `${/^[\w$]+$/.test(k) ? k : '…'}${of(k).length < objects.length ? '?' : ''}: ${kinds(of(k), deep - 1, room)}`).join(', ')}}`)
  }
  return [...out].join(' | ')
}
export const shape = (v) => shapes([v])
/** Of several values, as one. */
export const shapes = (all) => kinds(all, 7, { left: 4000 })

// ---- what may be somebody's ----

const WORD = /[\p{L}\p{N}\p{M}_$]+/gu
/** A word as names are written. "JobRow" is one of the code's. */
const NAME = /^\p{Lu}[\p{Ll}\p{M}]*$/u
/** Keys whose values name somebody, in any case. */
const WHO = /name|login|user|nick|handle|slug|mail|author|owner|person|contact/i
const ENOUGH = 20_000
/** GraphQL, and not some search for what's in `query`. */
const OP = /^(?:\s|#[^\n]*\n)*(?:(?:query|mutation|subscription|fragment)\b[^{]*)?\{/
/** Text inside a query is a value that someone put there. The rest of it is code. */
const TEXTS = /"""[^]*?"""|"(?:[^"\\\n]|\\.)*"/g

export const parse = (s) => {
  try {
    return s === undefined ? undefined : JSON.parse(s)
  } catch {
    return undefined
  }
}
/** The query in what was sent, if it's GraphQL: without the texts in it, and those apart. */
export function op(body) {
  const b = parse(body)
  if (typeof b?.query !== 'string' || !OP.test(b.query)) return
  return { name: b.operationName ?? /\b(?:query|mutation|subscription)\s+(\w+)/.exec(b.query)?.[1] ?? '', query: b.query.replace(TEXTS, '"…"'), texts: b.query.match(TEXTS) ?? [], variables: b.variables }
}

const empty = () => ({ whole: new Set(), names: new Set(), logins: new Set(), unsure: false })
/** Collects what's in some data: each text whole, the names in it, and the words of logins and the like. */
function collect(into, data, code = '') {
  const todo = [['', data]]
  for (let n = 0; todo.length; n++) {
    if (n > 200_000 || into.whole.size > ENOUGH || into.names.size > ENOUGH || into.logins.size > ENOUGH) return void (into.unsure = true)
    const [key, v] = todo.pop()
    if (typeof v === 'number' && Math.abs(v) >= 1000) into.whole.add(String(v))
    else if (typeof v === 'string') {
      const s = v.trim()
      const inner = /^[[{]/.test(s) ? parse(s) : undefined
      if (inner && typeof inner === 'object') todo.push([key, inner])
      if (s.length > 1 && s.length <= 2000) into.whole.add(s)
      const who = WHO.test(key) || (!/\s/.test(s) && /[@._+-]/.test(s))
      for (const [w] of s.matchAll(WORD)) {
        if (NAME.test(w)) into.names.add(w)
        if (who && w.length > 1 && !/^\d+$/.test(w)) into.logins.add(w.toLowerCase())
      }
    } else if (v && typeof v === 'object') {
      for (const [k, x] of Object.entries(v)) {
        if (k === '__typename') continue
        // Kept by who it's about. A field that the query asks for isn't.
        if (!Array.isArray(v) && /[\p{Ll}\p{M}]/u.test(k) && [...k.matchAll(WORD)].every(([w]) => NAME.test(w)) && !code.includes(k)) todo.push(['', k])
        todo.push([Array.isArray(v) ? key : k, x])
      }
    }
  }
}

/** Collects what was in a request and its answer. */
const from = (into, e) => {
  const o = op(e.body)
  // What's wrong is mostly the server's own words, and looked at on its own.
  const answer = parse(e.answer) ?? e.answer
  const errors = Array.isArray(answer?.errors) ? answer.errors : undefined
  const rest = errors ? { ...answer, errors: undefined } : answer
  for (const [w] of errors ? JSON.stringify(errors).matchAll(WORD) : []) if (NAME.test(w) && !o?.query.includes(w)) into.names.add(w)
  collect(into, [o ? [o.variables, o.texts] : parse(e.body) ?? e.body, e.sent, [...e.to.searchParams.values()]])
  collect(into, rest, o?.query)
}
/** All that may be somebody's in these things, in `gone`, which aren't kept any more, and in `fields`. */
export function tell(all, gone = empty(), fields = []) {
  const out = { whole: new Set(gone.whole), names: new Set(gone.names), logins: new Set(gone.logins), unsure: gone.unsure }
  for (const e of all) if (e.kind === 'asked') from(out, e)
  collect(out, fields)
  return out
}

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
  /** What was in requests and fields that aren't kept any more. */
  const gone = empty()
  /** Fields that were typed in, with what's in them now. */
  const typed = new Map()
  const field = (el) => (el.localName === 'select' ? [...(el.selectedOptions ?? [])].flatMap((o) => [o.value, o.textContent]) : el.value === undefined ? el.textContent : el.type === 'password' ? '' : el.value)
  const self = {
    shape,
    op,
    /** All that may be somebody's, so that it can be left out wherever else it turns up. */
    told: () => tell(all, gone, [...typed.values(), ...[...document.querySelectorAll('input, textarea, select, [contenteditable]')].map(field)]),
    /** Off while the page is being edited: presses then are not for the app. */
    presses: true,
    all: () => [...all],
    /** Hears of each thing that went wrong. */
    on: (f) => void listeners.add(f),
  }
  const add = (what) => {
    const e = { at: performance.now(), route: location.pathname, ...what }
    all.push(e)
    if (all.length > MOST) {
      const old = all.shift()
      if (old.kind === 'asked' && !all.some((x) => x.kind === 'asked' && x.answer === old.answer && x.body === old.body && x.to.href === old.to.href)) quietly(() => from(gone, old))
    }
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
        else if (!NOISE.test(words[0] ?? '')) add({ kind: 'log', level, text: cut(words.join(' ')) })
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
  addEventListener('input', (e) => quietly(() => {
    const el = e.composedPath()[0]
    if (ours(e) || !(el instanceof Element)) return
    typed.delete(el)
    typed.set(el, field(el))
    if (typed.size > 200) {
      const [[old, text]] = typed
      typed.delete(old)
      collect(gone, text)
    }
  }), true)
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

  /** What was sent, if it can be told without reading it: text as it is, a form as its values. */
  const sent = (body) => {
    if (body === undefined || body === null) return {}
    if (typeof body === 'string' && body.length < BODY) return { body }
    if (body instanceof URLSearchParams || body instanceof FormData) return { sent: [...body].map(([k, v]) => ({ [k]: typeof v === 'string' ? v : v.name })) }
    gone.unsure = true
    return {}
  }
  /** Notes a request. Gives a way to say how it ended. */
  const asks = (method, url, body) => {
    const to = new URL(url, location.href)
    // Scripts are only read by the toolbar, to know the app's own words.
    if (to.pathname.startsWith('/__live/') || /\.m?js$/.test(to.pathname) || !/^https?:$/.test(to.protocol)) return
    const e = add({ kind: 'asked', method: String(method).toUpperCase(), to, ...sent(body) })
    return (end) => {
      Object.assign(e, end, { took: performance.now() - e.at })
      e.bad = e.failed || e.status >= 500 || (!!e.answer && /"errors"\s*:\s*\[\s*\{/.test(e.answer))
      // Too late to be looked at with the rest.
      if (!all.includes(e)) from(gone, e)
      if (e.bad) wrong(e)
    }
  }
  /** Whether an answer is text that someone may be named in. */
  const text = (type) => /[/+]json\b|^text\/(?!css|javascript)/.test(type ?? '')
  /** Reads a copy of an answer, for as long as that costs the page next to nothing. */
  const read = async (res) => {
    const type = res.headers.get('content-type')
    if (!res.body || !text(type)) return
    const none = () => void (gone.unsure = true)
    if (type.startsWith('text/event-stream') || Number(res.headers.get('content-length')) > BODY) return none()
    const reader = res.clone().body.getReader()
    const decode = new TextDecoder()
    const late = setTimeout(() => reader.cancel().catch(() => {}), WAIT)
    const from = performance.now()
    let [out, size] = ['', 0]
    try {
      for (;;) {
        const { done, value } = await reader.read()
        if (done) return performance.now() - from < WAIT ? out + decode.decode() : none()
        if ((size += value.length) > BODY) return none()
        out += decode.decode(value, { stream: true })
      }
    } finally {
      clearTimeout(late)
      // The app may have stopped reading, and the connection only ends once both have.
      reader.cancel().catch(() => {})
    }
  }
  const real = globalThis.fetch
  globalThis.fetch = function (input, init) {
    const out = real.apply(this, arguments)
    const asked = quietly(() => {
      const r = input instanceof Request ? input : undefined
      if (r?.body && !init?.body) gone.unsure = true
      return asks(init?.method ?? r?.method ?? 'GET', r?.url ?? String(input), init?.body)
    })
    if (!asked) return out
    // The app gets what follows from ours. Otherwise a failure that nobody looks after would seem looked after.
    return out.then(
      (res) => {
        quietly(() => {
          const end = { status: res.status }
          read(res).then((answer) => quietly(() => asked({ ...end, answer })), () => quietly(() => asked(end)))
        })
        return res
      },
      (e) => {
        quietly(() => asked({ failed: e?.name !== 'AbortError' }))
        throw e
      },
    )
  }
  // These bring words that nothing here sees.
  for (const k of ['WebSocket', 'EventSource']) {
    if (globalThis[k]) globalThis[k] = new Proxy(globalThis[k], { construct: (...a) => ((gone.unsure = true), Reflect.construct(...a)) })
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
      const stop = () => (stopped = true)
      this.addEventListener('abort', stop, { once: true })
      // Once, because the app may use this one again.
      this.addEventListener('loadend', () => quietly(() => {
        this.removeEventListener('abort', stop)
        const answer = this.responseType === 'json' ? JSON.stringify(this.response) : text(this.getResponseHeader('content-type')) && (this.responseType === '' || this.responseType === 'text') ? this.responseText : undefined
        if (answer?.length >= BODY || (answer === undefined && text(this.getResponseHeader('content-type')))) gone.unsure = true
        asked({ status: this.status || undefined, failed: !this.status && !stopped, answer: answer && answer.length < BODY ? answer : undefined })
      }), { once: true })
    })
    return send.apply(this, arguments)
  }
  return self
}
