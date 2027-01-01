// Turns what the page recorded into text for whoever is to fix an error. One rule decides what gets in: a word
// has to be in the app's own scripts already. Names, numbers and anything else from a record isn't, so it
// stays here. What people see in the box is this text, and nothing else is sent.
import type { Entry, Recorder } from './types.ts'

/** What browsers say by themselves, in the words of each. The rest of their messages is in any large script. */
const SAID = `Cannot read properties of undefined null reading set setting is not a function an object constructor iterable defined access property can't evaluating
Uncaught Error TypeError ReferenceError RangeError SyntaxError URIError EvalError AggregateError DOMException NetworkError AbortError SecurityError QuotaExceededError
Failed to fetch when attempting resource Load failed Maximum call stack size exceeded too much recursion Invalid array length Unexpected token in JSON at position end of input
valid identifier Assignment constant variable before initialization convert circular structure Importing module script dynamically imported expected expression got string number boolean object
The operation was aborted insecure timed out network connection lost query mutation subscription and or of for with the a no
true false bigint symbol function Date Map Set File Blob link button input select textarea form label`
const WORD = /[\p{L}\p{N}\p{M}_$]+/gu
/** How much goes along, which is a little less than the gate takes. */
const MOST = 60
const PIECE = 800
const LINES = 180
const ALL = 20_000

let known: { from: string; words: Promise<Set<string>> } | undefined
/** Every word in the scripts this page has loaded. One that can't be read only means that more is left out. */
export function vocabulary(): Promise<Set<string>> {
  const ours = (u: string) => {
    const to = new URL(u, location.href)
    return to.origin === location.origin && !to.pathname.startsWith('/__live/') && /\.m?js$/.test(to.pathname)
  }
  const all = [...document.querySelectorAll<HTMLScriptElement | HTMLLinkElement>('script[src], link[rel=modulepreload]')].map((e) => ('src' in e ? e.src : e.href))
  const from = [...new Set([...all, ...performance.getEntriesByType('resource').map((e) => e.name)].filter(ours))].sort()
  if (known?.from !== from.join()) {
    const read = async () => {
      const texts = await Promise.all(from.map((u) => fetch(u).then((r) => (r.ok ? r.text() : ''), () => '')))
      return wordsOf(texts)
    }
    known = { from: from.join(), words: read() }
  }
  return known!.words
}
export const wordsOf = (texts: string[]): Set<string> => {
  const out = new Set<string>()
  // In a script, a line break inside some text is written as a letter, which would stick to the next word.
  for (const t of [SAID, ...texts]) for (const [w] of t.replace(/\\(?:[nrtbfv0]|u\{?[\da-fA-F]+\}?|x[\da-fA-F]{2})/g, ' ').matchAll(WORD)) out.add(w)
  return out
}

/** Every text and long number in something a server said or was told, and the names in them. */
function values(all: unknown[]): { whole: string[]; names: Set<string> } {
  const [whole, names, todo] = [new Set<string>(), new Set<string>(), [...all]]
  for (let n = 0; todo.length && n < 200_000; n++) {
    const v = todo.pop()
    if (typeof v === 'string' || (typeof v === 'number' && Math.abs(v) >= 1000)) {
      const s = String(v).trim()
      if (s.length < 2 || s.length > 2000) continue
      whole.add(s)
      // "Mark" may well be a word in some script. Here it's someone.
      for (const [w] of s.matchAll(WORD)) if (/^\p{Lu}[\p{Ll}\p{M}]/u.test(w)) names.add(w)
    } else if (v && typeof v === 'object') for (const [k, x] of Object.entries(v)) if (k !== '__typename') todo.push(x)
  }
  // Long ones first, or a part of one would be taken out of the middle of it.
  return { whole: [...whole].sort((a, b) => b.length - a.length), names }
}

/** Leaves out what isn't in the code, and what is in a record. `others` are names from elsewhere. */
export function cleaner(code: Set<string>, records: unknown[], others: string[] = []): (text: string) => string {
  const { whole, names } = values(records)
  for (const n of others) names.add(n)
  // A single small word that is in the code too, such as a status, says nothing about anyone.
  const mine = whole.filter((v) => !(/^[a-z_]+$/.test(v) && code.has(v)))
  const edge = '[\\p{L}\\p{N}_]'
  return (text) => {
    let t = text
    for (const v of mine) if (t.includes(v)) t = t.replace(new RegExp(`(?<!${edge})${v.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&')}(?!${edge})`, 'gu'), '…')
    return t
      // Phone numbers, dates and the like, which are short numbers side by side.
      .replace(/\d[\d\s().:/-]{5,}\d/g, '…')
      .replace(WORD, (w) => (/^\d+$/.test(w) ? (w.length < 4 ? w : '…') : code.has(w) && !names.has(w) ? w : '…'))
      .replace(/…(?:[^\p{L}\p{N}\n[\]{}]{0,3}…)+/gu, '…')
  }
}

const parse = (s: string | undefined): unknown => {
  try {
    return s === undefined ? undefined : JSON.parse(s)
  } catch {
    return undefined
  }
}
const errorsIn = (answer: unknown) => {
  const all = (answer as { errors?: { message?: unknown; path?: unknown[]; extensions?: { code?: unknown } }[] } | undefined)?.errors
  return Array.isArray(all) ? all.slice(0, 5) : []
}
/** An answer without what went wrong, which is mostly the server's own words and no record. */
const data = (answer: unknown) => (errorsIn(answer).length ? { ...(answer as object), errors: undefined } : answer)
/** Who or what an error from the server calls by name, unless the query does too. */
const called = (e: Entry & { kind: 'asked' }) => errorsIn(parse(e.answer)).flatMap((x) => [...String(x?.message).matchAll(WORD)].slice(1).map(([w]) => w).filter((w) => /^\p{Lu}[\p{Ll}\p{M}]/u.test(w) && !e.body?.includes(w)))
const short = (s: string) => (s.length > PIECE ? `${s.slice(0, PIECE)}…` : s)
type Op = { query: string; variables?: unknown; operationName?: string }
/** GraphQL, and not some search for what's in `query`. */
const isOp = (v: unknown): v is Op => /^\s*(?:#.*\s+)*(?:(?:query|mutation|subscription|fragment)\b[^{]*)?\{/.test(String((v as Op | undefined)?.query))
/** Text inside a query is a value that someone put there. The rest of it is code. */
const TEXTS = /"(?:[^"\\]|\\.)*"/g
const sent = (body: unknown): unknown => (isOp(body) ? [body.variables, body.query.match(TEXTS)?.map((t) => t.slice(1, -1))] : body)
/** What to call a request, without anything that's in its address. */
const named = (e: Entry & { kind: 'asked' }) => {
  const body = parse(e.body)
  return isOp(body) ? (body.operationName ?? /\b(?:query|mutation|subscription)\s+(\w+)/.exec(body.query)?.[1] ?? '') : ''
}
/** The same request, asked again. */
export const sameAs = (a: Entry, b: Entry): boolean => a.kind === 'asked' && b.kind === 'asked' && a.method === b.method && a.to.pathname === b.to.pathname && named(a) === named(b)

export interface Report {
  /** One line on what went wrong, for the person. */
  what: string
  text: string
}

/** `about` is the error they ask about, if there is one. */
export function report(rec: Recorder, all: Entry[], code: Set<string>, about?: Entry): Report {
  const asked = all.filter((e) => e.kind === 'asked')
  const typed = [...document.querySelectorAll<HTMLInputElement>('input, textarea')].map((f) => f.value)
  const clean = cleaner(code, [typed, ...asked.flatMap((e) => [sent(parse(e.body)), data(parse(e.answer))])], asked.flatMap(called))
  const where = (to: URL) => `${to.origin === location.origin ? '' : clean(to.host)}${clean(to.pathname)}${to.search ? `?${clean([...to.searchParams.keys()].join('&'))}` : ''}`
  const spot = (tag: string, mark?: string) => `<${clean(tag)}>${mark ? ` [${mark}]` : ''}`
  const end = about?.at ?? all.at(-1)?.at ?? 0
  const message = (e: { name: string; message: string }) => clean(`${e.name}: ${e.message}`)
  const calls = (stack: string) => {
    const names = [...stack.matchAll(/^\s*(?:at (?:async |new )?)?([\w$.<>]+)(?: \(|@)/gm)].map((m) => clean(m[1]!)).filter((n) => n !== '…')
    return [...new Set(names)].slice(0, 15).join(' < ')
  }

  const failure = (e: Entry & { kind: 'asked' }): string => {
    const errors = errorsIn(parse(e.answer))
    if (errors.length) return clean(errors.map((x) => [x?.message, x?.extensions?.code, x?.path?.join('.')].filter(Boolean).join(', ')).join('; '))
    return e.status ? `status ${e.status}` : 'no answer'
  }
  // The newest few in full, and every one that failed.
  const full = new Set<Entry>([...asked.filter((e) => e.bad).slice(-4), ...asked.filter((e, i) => !asked.slice(i + 1).some((x) => sameAs(e, x))).slice(-6)])
  const lines = (e: Entry): string[] => {
    if (e.kind === 'went') return [`went to ${clean(e.to)}`]
    if (e.kind === 'did') return [`${e.what} ${spot(e.tag, e.mark)}`]
    if (e.kind === 'log') return [`logged (${e.level}): ${short(clean(e.text))}`]
    if (e.kind === 'error') {
      return [
        `error, ${e.how}: ${message(e.error)}`,
        ...[calls(e.error.stack)].filter(Boolean).map((c) => `  functions, innermost first: ${c}`),
        ...(e.cause ? [`  caused by ${message(e.cause)}`] : []),
        ...e.parts.flatMap((p) => [
          `  component [${p.id}]${p.props ? `, made ${p.times === 1 ? 'once' : `${p.times} times`} with ${short(clean(p.props))}` : ''}`,
          ...(p.state?.length ? [`  component [${p.id}] holds the state ${short(clean(p.state.join(', ')))}`] : []),
        ]),
      ]
    }
    const body = parse(e.body)
    const head = `asked ${e.method} ${where(e.to)}${named(e) ? ` for ${clean(named(e))}` : ''}: ${e.bad ? `failed, ${failure(e)}` : (e.status ?? 'stopped, or still waiting')}${e.took ? `, after ${Math.round(e.took)} ms` : ''}`
    if (!full.has(e)) return [head]
    const answer = parse(e.answer)
    return [
      head,
      ...(isOp(body) ? [`  query: ${short(clean(body.query.replace(TEXTS, '"…"').replace(/\s+/g, ' ').trim()))}`, ...(body.variables ? [`  variables: ${short(clean(rec.shape(body.variables)))}`] : [])] : body === undefined ? [] : [`  sent: ${short(clean(rec.shape(body)))}`]),
      ...(answer === undefined ? [] : [`  answer: ${short(clean(rec.shape(answer)))}`]),
    ]
  }

  const out: string[] = []
  let [room, rows] = [ALL, LINES]
  const size = new TextEncoder()
  const last = about && !all.includes(about) ? [...all, about] : all
  for (const e of last.slice(-MOST).reverse()) {
    const s = (e.at - end) / 1000
    const [first, ...rest] = lines(e)
    const when = e === about ? 'NOW, and this is what they ask about' : `${Math.abs(s).toFixed(1)} s ${s > 0 ? 'later' : 'before'}`
    const text = [`${when}: ${first}`, ...rest].join('\n')
    if ((room -= size.encode(text).length + 1) < 0 || (rows -= rest.length + 1) < 0) break
    out.unshift(text)
  }
  const what = !about ? '' : about.kind === 'error' ? message(about.error) : about.kind === 'asked' ? `${named(about) ? clean(named(about)) : where(about.to)}: ${failure(about)}` : ''
  return { what, text: out.join('\n') || 'Nothing was recorded.' }
}
