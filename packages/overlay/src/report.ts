// Turns what the page recorded into text for whoever is to fix an error. One rule decides what gets in: a word
// has to be in the app's own scripts already. Names, numbers and anything else from a record isn't, so it
// stays here. What people see in the box is this text, and nothing else is sent.
import type { Entry, Recorder, Told } from './types.ts'

/** What browsers say by themselves, in the words of each. The rest of their messages is in any large script. */
const SAID = `Cannot read properties of undefined null reading set setting is not a function an object constructor iterable defined access property can't evaluating
Uncaught Error TypeError ReferenceError RangeError SyntaxError URIError EvalError AggregateError DOMException NetworkError AbortError SecurityError QuotaExceededError
Failed to fetch when attempting resource Load failed Maximum call stack size exceeded too much recursion Invalid array length Unexpected token in JSON at position end of input
valid identifier Assignment constant variable before initialization convert circular structure Importing module script dynamically imported expected expression got string number boolean object
The operation was aborted insecure timed out network connection lost query mutation subscription and or of for with the a no
true false bigint symbol function Date Map Set File Blob link button input select textarea form label
Cannot Could Failed Invalid Unable Missing Unknown Internal Server Not Validation Argument Variable Expected Bad Request Unauthorized Forbidden Permission denied Access Timeout`
const WORD = /[\p{L}\p{N}\p{M}_$]+/gu
/** The browser's words, which are nobody's name here. */
const own = new Set(SAID.match(WORD))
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
      const texts = await Promise.all(from.map((u) => fetch(u).then((r) => (r.ok ? r.text() : '')).catch(() => ((known = undefined), ''))))
      return wordsOf(texts)
    }
    known = { from: from.join(), words: read() }
  }
  return known!.words
}
/** The words of some scripts, and after a slash the parts of addresses in them. */
export const wordsOf = (texts: string[]): Set<string> => {
  const out = new Set<string>(own)
  for (const text of texts) {
    // In a script, a line break inside some text is written as a letter, which would stick to the next word.
    const t = text.replace(/\\(?:[nrtbfv0]|u\{?[\da-fA-F]+\}?|x[\da-fA-F]{2})/g, ' ')
    for (const [w] of t.matchAll(WORD)) out.add(w)
    for (const m of t.matchAll(/\/([\w$.-]+)|["'`]([\w$.-]+)(?=[/"'`])/g)) out.add(`/${m[1] ?? m[2]}`)
  }
  return out
}

/** What is surely code in a browser's own message, and no name that the app put there. */
const CODE = /(\((?:reading|setting|evaluating) '[^'\n]*'\)|property "[^"\n]*"(?:, [\w$.[\]]+ is (?:null|undefined))?)/

export interface Clean {
  /** For what is code by itself, such as a query: only words that are in the scripts. */
  code(text: string): string
  /** For kinds of values with their names: and nothing that somebody is called. */
  kinds(text: string): string
  /** For messages and log lines, in which a name can stand anywhere: and not in small letters either. */
  said(text: string): string
  /** For addresses. Each part has to be one that the code has, too. */
  path(text: string): string
}
/** Leaves out what isn't in the code, and what was in a record or a field. */
export function cleaner(code: Set<string>, told: Told): Clean {
  // A single small word that is in the code too, such as a status, says nothing about anyone. Long ones
  // first, or a part of one would be taken out of the middle of it.
  const mine = [...told.whole].filter((v) => !(/^[a-z_][\w$]*$/.test(v) && code.has(v))).sort((a, b) => b.length - a.length)
  const names = new Set([...told.names].filter((w) => !own.has(w)))
  const small = new Set([...told.logins, ...[...names].map((w) => w.toLowerCase())].filter((w) => !own.has(w)))
  const edge = '[\\p{L}\\p{N}_]'
  const whole = (text: string) => {
    let t = text
    for (const v of mine) if (t.includes(v)) t = t.replace(new RegExp(`(?<!${edge})${v.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&')}(?!${edge})`, 'gu'), '…')
    return t
  }
  // Amounts, phone numbers, dates and the like, which are short numbers side by side.
  const numbers = (text: string) => text.replace(/\d(?:[ \t\u00a0().:/,'’-]*\d){3,}(?:\.\d+)?/g, '…')
  const words = (text: string, may: (w: string) => boolean) => text
    .replace(WORD, (w) => (/^\d+$/.test(w) ? (w.length < 4 ? w : '…') : may(w) ? w : '…'))
    .replace(/…(?:[^\p{L}\p{N}\n[\]{}]{0,3}…)+/gu, '…')
  const fine = (w: string) => code.has(w) && !names.has(w)
  // Where not all could be looked at, a capital letter is enough to leave a word out, unless it's one like JobRow.
  const quiet = (w: string) => fine(w) && !small.has(w.toLowerCase()) && !(told.unsure && /^\p{Lu}[\p{Ll}\p{M}]*$/u.test(w) && !own.has(w))
  return {
    code: (t) => words(numbers(t), (w) => code.has(w)),
    kinds: (t) => words(whole(t), fine),
    said: (t) => whole(t).split(CODE).map((x, i) => words(numbers(x), i % 2 ? fine : quiet)).join(''),
    path: (t) => t.split('/').map((x) => (x && !code.has(`/${x}`) ? '…' : words(numbers(x), quiet))).join('/'),
  }
}

const parse = (s: string | undefined): unknown => {
  try {
    return s === undefined ? undefined : JSON.parse(s)
  } catch {
    return undefined
  }
}
type Wrong = { message?: unknown; msg?: unknown; path?: unknown; extensions?: { code?: unknown } } | string | null
const errorsIn = (answer: unknown): Wrong[] => {
  const all = (answer as { errors?: unknown } | null | undefined)?.errors
  return Array.isArray(all) ? all.slice(0, 5) : []
}
const short = (s: string) => (s.length > PIECE ? `${s.slice(0, PIECE)}…` : s)
/** The same request, asked again. */
export const sameAs = (rec: Recorder, a: Entry, b: Entry): boolean => a.kind === 'asked' && b.kind === 'asked' && a.method === b.method && a.to.pathname === b.to.pathname && rec.op(a.body)?.name === rec.op(b.body)?.name

export interface Report {
  /** One line on what went wrong, for the person. */
  what: string
  text: string
}

/** `about` is the error they ask about, if there is one. */
export function report(rec: Recorder, all: Entry[], code: Set<string>, about?: Entry): Report {
  const asked = all.filter((e) => e.kind === 'asked')
  const clean = cleaner(code, rec.told())
  const named = (e: Entry & { kind: 'asked' }) => clean.code(rec.op(e.body)?.name ?? '')
  const where = (to: URL) => `${to.origin === location.origin ? '' : clean.said(to.host)}${clean.path(to.pathname)}${to.search ? `?${clean.kinds([...new Set(to.searchParams.keys())].join('&'))}` : ''}`
  const spot = (tag: string, mark?: string) => `<${clean.code(tag)}>${mark ? ` [${mark}]` : ''}`
  const end = about?.at ?? all.at(-1)?.at ?? 0
  const message = (e: { name: string; message: string }) => clean.said(`${e.name}: ${e.message}`)
  const calls = (stack: string) => {
    // From here on it's React's own.
    const mine = stack.split(/^.*react[-_]stack[-_]bottom[-_]frame/m)[0]!
    const names = [...mine.matchAll(/^\s*(?:at (?:async |new )?)?([\w$.<>]+)(?: \(|@)/gm)].map((m) => clean.code(m[1]!)).filter((n) => !n.includes('…'))
    return [...new Set(names)].slice(0, 15).join(' < ')
  }

  const failure = (e: Entry & { kind: 'asked' }): string => {
    const errors = errorsIn(parse(e.answer)).map((x) => (typeof x === 'string' ? x : [x?.message ?? x?.msg, x?.extensions?.code, Array.isArray(x?.path) ? x.path.join('.') : x?.path].filter((v) => typeof v === 'string').join(', ')))
    return errors.some(Boolean) ? clean.said(errors.filter(Boolean).join('; ')) : e.status ? `status ${e.status}` : 'no answer'
  }
  // The newest few in full, and every one that failed.
  const full = new Set<Entry>([...asked.filter((e) => e.bad).slice(-4), ...asked.filter((e, i) => !asked.slice(i + 1).some((x) => sameAs(rec, e, x))).slice(-6)])
  const lines = (e: Entry): string[] => {
    if (e.kind === 'went') return [`went to ${clean.path(e.to)}`]
    if (e.kind === 'did') return [`${e.what} ${spot(e.tag, e.mark)}`]
    if (e.kind === 'log') return [`logged (${e.level}): ${short(clean.said(e.text))}`]
    if (e.kind === 'error') {
      return [
        `error, ${e.how}: ${message(e.error)}`,
        ...[calls(e.error.stack)].filter(Boolean).map((c) => `  functions, innermost first: ${c}`),
        ...(e.cause ? [`  caused by ${message(e.cause)}`] : []),
        ...e.parts.flatMap((p) => [
          `  component [${p.id}]${p.props ? `, made ${p.times === 1 ? 'once' : `${p.times} times`} with ${short(clean.kinds(p.props))}` : ''}`,
          ...(p.state?.length ? [`  component [${p.id}] holds the state ${short(clean.kinds(p.state.join(', ')))}`] : []),
        ]),
      ]
    }
    const op = rec.op(e.body)
    const body = parse(e.body) ?? e.sent
    const head = `asked ${e.method} ${where(e.to)}${named(e) ? ` for ${named(e)}` : ''}: ${e.bad ? `failed, ${failure(e)}` : (e.status ?? 'stopped, or still waiting')}${e.took ? `, after ${Math.round(e.took)} ms` : ''}`
    if (!full.has(e)) return [head]
    const answer = parse(e.answer)
    return [
      head,
      ...(op ? [`  query: ${short(clean.code(op.query.replace(/\s+/g, ' ').trim()))}`, ...(op.variables ? [`  variables: ${short(clean.kinds(rec.shape(op.variables)))}`] : [])] : body === undefined ? [] : [`  sent: ${short(clean.kinds(rec.shape(body)))}`]),
      ...(answer === undefined ? [] : [`  answer: ${short(clean.kinds(rec.shape(answer)))}`]),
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
  const what = !about ? '' : about.kind === 'error' ? message(about.error) : about.kind === 'asked' ? `${named(about) ? named(about) : where(about.to)}: ${failure(about)}` : ''
  return { what, text: out.join('\n') || 'Nothing was recorded.' }
}
