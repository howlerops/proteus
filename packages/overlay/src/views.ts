// What every part of the toolbar says, from what is going on. Nothing here asks the gate for anything.
import { type Child, h, icon, type Kid, type V } from './dom.ts'
import { type Kind, linkOf, nameOf, pageName, say, words } from './page.ts'
import type { Report } from './report.ts'
import type { Ask, Change, Entry, Inspect, State } from './types.ts'

export interface Picked {
  el: HTMLElement
  marks: string[]
  info: Inspect
  route: string
  /** What is typed but not yet changed, by the number of the text. */
  drafts: Map<number, string>
  kinds: Kind[]
  /** Why each can't be changed, if it can't. */
  whys: string[]
}
export interface Asking {
  marks: string[]
  about: string
  to?: Ask
  /** The error it's about. */
  error?: Entry
  /** What the page recorded, to go along. Nothing while it's being put together. */
  recorded?: Report | 'soon'
}
export interface Model {
  state: State
  on: boolean
  busy: boolean
  /** The sign-in ran out. Only the card about that is left. */
  out: boolean
  open: 'changes' | 'words' | undefined
  picked: Picked | undefined
  /** Writing a request: about what was tapped, about the page, or in reply to an earlier result. */
  asking: Asking | undefined
  /** Something that went wrong on the page, until they've dealt with it. */
  problem: Entry | undefined
  /** Which harness they picked, if not the usual one. */
  by: string | undefined
  draft: string
  /** They were leaving a box with words in it that aren't saved. */
  nag: boolean
  note: { text: string; at?: number; key: number; calm?: boolean } | undefined
  latest: { change: number } | { ask: number } | undefined
  /** The page is shown without this change. */
  without: number | undefined
  /** The change that the page was taken to, and whether it was found there. */
  showing: { id: number; found: boolean | undefined } | undefined
  /** Requests on their way out, which can still be put back. */
  going: Map<number, ReturnType<typeof setTimeout>>
  skip: Set<number>
  read: Set<number>
  texts: HTMLElement[]
  told: { text: string; key: number }
  soon: boolean
  /** Only signing in again puts the end off. */
  fixed: boolean
  copied: boolean
}
export interface Acts {
  start(): void
  stop(): void
  list(which: 'changes' | 'words'): void
  shut(): void
  close(): void
  ask(about?: Picked): void
  reply(to: Ask): void
  follow(el: HTMLElement, to: string): void
  send?(ids: number[]): void
  nothing(): void
  typed(i: number | undefined, text: string): void
  save(): void
  style(look: string, to: string | null, now: string): void
  request(): void
  /** Opens the box about what went wrong. */
  fix(): void
  /** Takes what the page recorded along, or leaves it out. */
  along(): void
  /** Copies it for an agent of their own. */
  take(): void
  ignore(): void
  by(id: string): void
  discard(): void
  dismiss(): void
  label(): void
  peek(id: number): void
  undo(id: number): void
  keep(id: number): void
  back?(id: number): void
  show(c: Change): void
  again(): void
  tick(id: number): void
  accept(id: number): void
  remove(id: number): void
  putBack(id: number): void
  pick(el: HTMLElement): void
  point(el: HTMLElement): void
  stay(): void
  normal(): void
  copy(): void
  sized(): void
  look(id: number): string
  results(): string
}

export const unsent = (s: State) => s.changes.filter((c) => !c.sent)
export const asks = (s: State) => (s.asks ?? []).filter((a) => !a.sent)
export const typedIn = (p: Picked, i: number) => p.drafts.get(i)?.replace(/\s+/g, ' ').trim()
/** The words typed in a box that are not what is there already. */
export const unsaved = (p: Picked | undefined): string[] => (p?.info.texts ?? []).map((t, i) => [typedIn(p!, i), t.text]).filter(([d, t]) => d !== undefined && d !== t).map(([d]) => d!)
/** Previews open only where the browser can lock them in. The gate has the last word on which. */
const previews = () => / Chrom(e|ium)\//.test(navigator.userAgent)
const day = (at: number) => {
  const d = new Date(at * 1000)
  return d.toDateString() === new Date().toDateString() ? 'today' : d.toLocaleDateString('en', { day: 'numeric', month: 'long' })
}

export function views(m: Model, a: Acts): Kid[] {
  const s = m.state
  // Never switched off for real while something is being done: that would throw the focus away.
  const button = (key: string, label: string | V, act: () => void, cls = '', name?: string, more: Kid[] = []): V =>
    h('button', { key, type: 'button', class: cls, 'aria-label': name, title: typeof label === 'string' ? undefined : name, 'aria-disabled': m.busy ? 'true' : undefined, on: { click: () => void (m.busy || act()) } }, label, ...more)
  const away = (key: string, href: string, label: string, cls: string, name?: string) => h('a', { key, class: `button ${cls}`, href, target: '_blank', rel: 'noopener', 'aria-label': name }, label)
  const error = () => m.note && h('p', { key: `note${m.note.key}`, id: 'err', class: m.note.calm ? 'calm' : 'err', role: 'alert' }, m.note.text)
  const head = (title: string, shut: () => void): V => h('div', { key: 'top', class: 'top' }, h('h2', { key: 'h', id: 'box-h', tabIndex: -1 }, title), button('x', icon('x'), shut, 'icon sm quiet', 'Close'))
  const soon = () => m.soon && h('div', { key: 'soon', class: 'soon' }, h('span', {}, 'You’ll be signed out soon.'), !m.fixed ? button('stay', 'Stay signed in', a.stay, 'sm outline') : s.home ? away('stay', s.home, 'Stay signed in', 'sm outline') : undefined)
  /** Said by screen readers, wherever the focus is. */
  const aloud = (here: boolean) => h('div', { key: 'live', class: 'sr', role: 'status' }, here && m.told.text ? h('span', { key: m.told.key }, m.told.text) : undefined)
  const more = (text: string) => h('p', { key: 'more', class: 'hint', id: 'more' }, text)

  const bar = (): V => {
    const n = unsent(s).length + asks(s).filter((x) => (x.step === 'kept' || x.step === 'ready') && !m.going.has(x.id)).length
    const count = n ? [h('span', { class: 'count' }, String(n))] : []
    return h('div', { key: 'bar', class: 'float bar', role: 'group', 'aria-label': 'Page editor' },
      ...(!m.on
        ? [button('edit', icon('pen'), a.start, '', undefined, ['Edit page', ...count])]
        : [button('changes', 'Changes ', () => a.list('changes'), '', undefined, count), button('words', 'Words', () => a.list('words'), '', 'Words on this page'), ...(s.ask ? [button('ask', 'Ask', () => a.ask())] : []), h('i', { key: 'line' }), button('done', 'Done', a.stop)]))
  }

  const toast = (): V | undefined => {
    const show = (cls: string, ...kids: Kid[]) => h('div', { key: 'toast', class: `float toast ${cls}`, role: 'group', 'aria-label': 'Message' }, ...kids)
    if (m.note) return show('', h('span', { key: `note${m.note.key}`, class: m.note.calm ? 'calm' : 'err', role: 'alert' }, m.note.text), button('x', icon('x'), a.dismiss, 'sm icon quiet', 'Dismiss'))
    const warn = soon()
    const shown = m.showing && s.changes.find((c) => c.id === m.showing!.id)
    if (m.showing && shown) {
      const text = shown.cold ? `${say(shown)}. You’ll see it once it’s live.` : m.showing.found === false ? `${say(shown)}. It isn’t on the screen now. It may be in a part that is closed.` : m.without === shown.id ? `Before: ${shown.look ? 'without the new style' : `“${shown.from}”`}` : say(shown)
      return show('tall', ...(warn ? [warn] : []), h('span', { key: 'text' }, text), h('div', { key: 'row', class: 'row' }, ...(shown.cold || m.showing.found === false ? [] : [peek(shown, 'outline')]), button('again', 'Back to the list', a.again, 'sm primary')))
    }
    if (warn) return show('', warn)
    const broke = m.problem && show('', h('span', { key: 'text' }, 'Something went wrong on this page.'), button('fix', s.ask ? 'Get it fixed' : 'See what', a.fix, 'sm quiet'), button('x', icon('x'), a.ignore, 'sm icon quiet', 'Dismiss'))
    if (!m.on) return broke
    const c = m.latest && 'change' in m.latest ? s.changes.find((x) => x.id === (m.latest as { change: number }).change) : undefined
    if (c) return show('', h('span', { key: 'text' }, m.without === c.id ? 'This is how it was before.' : changed(c)), ...(c.cold ? [] : [peek(c, 'quiet')]), button('undo', 'Undo', () => a.undo(c.id), 'sm quiet'))
    const all = asks(s).filter((x) => !m.going.has(x.id))
    const news = (m.latest && 'ask' in m.latest ? all.find((x) => x.id === (m.latest as { ask: number }).ask) : undefined) ?? all.find((x) => x.step === 'ready') ?? all.find((x) => x.step === 'failed' && !m.read.has(x.id)) ?? all.find((x) => x.step === 'working')
    if (news && news.step !== 'kept') return show('', h('span', { key: 'text' }, asked(news)), ...(news.step === 'working' ? [] : [button('see', news.step === 'ready' ? 'See it' : 'See why', () => a.list('changes'), 'sm quiet')]))
    if (broke) return broke
    if (!unsent(s).length) return show('', h('span', { key: 'text' }, 'Tap anything to change it'))
  }
  const peek = (c: Change, cls: string) => button('peek', m.without === c.id ? 'After' : 'Before', () => a.peek(c.id), `sm ${cls}`)

  /** Under the fields of a box: what went wrong, and the way on. */
  const foot = (go: string, doing: string, act: () => void, unfinished: string): Kid[] => [
    ...(m.nag && !m.note ? [h('p', { key: 'nag', id: 'err', class: 'err', role: 'alert' }, unfinished)] : []),
    ...[error()].filter((x) => !!x),
    h('div', { key: 'go', class: 'row end' }, m.nag && button('discard', 'Don’t keep them', a.discard, 'outline sm'), button('go', m.busy ? doing : go, act, 'primary sm')),
  ]
  const enter = (act: () => void) => (_: unknown, e: Event) => {
    const k = e as KeyboardEvent
    // Enter also picks a suggestion while someone is writing Japanese or Chinese.
    if (k.key !== 'Enter' || k.isComposing) return
    k.preventDefault()
    if (!m.busy) act()
  }

  const box = (p: Picked): V => {
    const { info, kinds } = p
    const fields = info.texts.some((t) => t.state === 'words')
    const shared = info.texts.some((t) => t.state === 'words' && t.shared)
    const body: Kid[] = []
    for (const [i, t] of info.texts.entries()) {
      const k = kinds[i]!
      const bad = m.note?.at === i || (m.nag && typedIn(p, i) !== undefined && typedIn(p, i) !== t.text)
      const label = info.texts.length > 1 || !k.shown ? h('span', { key: 'name', class: 'hint' }, k.name) : undefined
      if (t.state === 'words')
        body.push(h('label', { key: `t${i}` }, label, h('textarea', { key: 'area', id: `f${i}`, value: p.drafts.get(i) ?? t.text, rows: 1, readOnly: m.busy, 'aria-label': k.name, 'aria-invalid': bad ? 'true' : undefined, 'aria-describedby': bad ? 'err' : undefined, on: { input: (el) => a.typed(i, el.value), keydown: enter(a.save) } })))
      else if (info.texts.length > 1) body.push(h('div', { key: `t${i}`, class: 'other' }, label, h('div', { class: 'data' }, t.text), p.whys[i] !== p.whys[i + 1] && h('p', { class: 'hint' }, p.whys[i]!)))
    }
    const both = kinds.some((k) => k.shown) && kinds.findIndex((k) => k.aloud && !k.shown)
    if (typeof both === 'number' && both >= 0) body.push(h('p', { key: 'aloud', class: 'hint' }, `People who listen to the page hear “${info.texts[both]!.text}” here, so change that too.`))
    if (!info.texts.length) body.push(h('p', { key: 'why', id: 'why' }, 'There are no words to change here.'))
    else if (info.texts.length === 1 && !fields) body.push(h('p', { key: 'why', id: 'why' }, p.whys[0]!))
    if (s.local && info.texts.length && !fields) body.push(h('div', { key: 'local', class: 'row' }, button('label', 'No, it’s a label', a.label, 'sm outline')))
    if (shared) body.push(more('Other places use this too, so it changes there as well.'))
    if (fields) body.push(...foot('Change', 'Changing…', a.save, 'You haven’t pressed Change yet, so these words aren’t kept.'))
    else body.push(...[error()].filter((x) => !!x))
    const warn = soon()
    // As it leads now. The element itself may change under the box.
    const link = linkOf(p.el)?.href
    return h('div', { key: 'pop', class: 'float pop', role: 'dialog', 'aria-labelledby': 'box-h', 'aria-describedby': !fields && info.texts.length < 2 ? 'why' : shared ? 'more' : undefined },
      head(nameOf(p.el), a.close), warn, ...body, info.lookAt && info.looks.length ? looks(p, !fields) : undefined,
      (link || s.ask) && h('div', { key: 'bigger', class: 'row more' }, link && button('follow', 'Go to this page', () => a.follow(p.el, link), 'outline sm'), s.ask && button('ask', 'Want something bigger? Ask for it', () => a.ask(p), 'outline sm')))
  }

  const looks = ({ marks, info }: Picked, open: boolean): V => {
    const here = marks[0] ? document.querySelectorAll(`[data-le="${CSS.escape(marks[0])}"]`).length : 0
    const where = info.shared ? 'This look is shared with other places, so it changes there as well.' : here > 1 ? `Changes all ${here} of these on this page.` : undefined
    const sets = info.looks.map((l) =>
      h('fieldset', { key: l.name }, h('legend', {}, l.name), h('div', { class: 'opts' }, ...(s.looks.find((x) => x.name === l.name)?.options ?? []).map((o) => {
        const now = l.now === o.class
        const b = button(`${l.name} ${o.name}`, o.name, () => a.style(l.name, now ? null : o.class, o.class))
        b.props['aria-pressed'] = String(now)
        // A tick as well, for whoever can't tell the colors apart.
        if (now) b.kids.unshift(icon('ok'))
        return b
      }))))
    return h('details', { key: 'style', open, on: { toggle: a.sized } }, h('summary', { key: 'name' }, 'Style'), where && h('p', { class: 'hint' }, where), ...sets)
  }

  /** Exactly what goes along, for whoever wants to see it. */
  const recording = (r: Report | 'soon'): V =>
    r === 'soon' ? h('p', { key: 'rec', class: 'hint' }, 'Looking at what happened…') : h('details', { key: 'rec', on: { toggle: a.sized } }, h('summary', { key: 'name' }, 'See what goes along'), h('pre', { key: 'text', class: 'data', tabIndex: 0 }, r.text))
  const LEFT_OUT = 'It gets what the page recorded just now: what was pressed, loaded and logged, and the page’s address. Names, numbers and other values are left out of the rest.'
  const who = () => {
    const all = s.harnesses ?? []
    if (all.length < 2) return
    const now = all.find((x) => x.id === m.by) ?? all[0]!
    return h('fieldset', { key: 'who', class: 'who' }, h('legend', {}, 'Who does it'), h('div', { class: 'opts' }, ...all.map((x) => {
      const b = button(x.id, x.name, () => a.by(x.id))
      b.props['aria-pressed'] = String(x === now)
      if (x === now) b.kids.unshift(icon('ok'))
      return b
    })))
  }

  const askBox = ({ about, to, error: broke, recorded }: Asking): V => {
    const bad = !!m.note || m.nag
    const blind = previews() ? '' : ' You have to look at the result before you can add it, and this browser can’t show it. Chrome and Edge can, on a computer or an Android phone.'
    const what = to ? 'What should be different?' : broke ? 'What were you doing? You can leave this empty.' : 'What would you like?'
    const how = to
      ? `The AI goes on from its last result for “${to.text}”, and you look at the new one. You keep the last one until then.`
      : !s.ask
        ? 'Paste it to a coding agent that has this code, or to a developer. Names, numbers and other values are left out.'
        : broke || recorded
          ? `An AI looks for the cause and makes the change in a copy, and you see it before anything is kept. ${LEFT_OUT}${blind}`
          : `An AI makes the change in a copy, and you see it before anything is kept. It gets your words and the code, not what the page shows.${blind}`
    return h('div', { key: 'askbox', class: 'float pop', role: 'dialog', 'aria-labelledby': 'box-h', 'aria-describedby': 'more' },
      head(to ? 'Nearly, but…' : broke ? 'Something went wrong' : `Change ${about}`, a.close), soon(),
      broke && recorded && recorded !== 'soon' && h('p', { key: 'broke', class: 'data' }, recorded.what),
      h('label', { key: 'ask' }, broke && h('span', { key: 'name', class: 'hint' }, what), h('textarea', { key: 'area', id: 'f', value: m.draft, rows: broke ? 2 : 3, readOnly: m.busy, 'aria-label': what, placeholder: to ? 'For example: make it smaller' : broke ? 'For example: I opened a customer' : 'For example: show the newest ones first', 'aria-invalid': bad ? 'true' : undefined, 'aria-describedby': bad ? 'err' : undefined, on: { input: (el) => a.typed(undefined, el.value) } })),
      !to && !broke && s.errors && h('label', { key: 'along', class: 'check' }, h('input', { key: 'box', type: 'checkbox', checked: !!recorded, on: { change: a.along } }), 'Something is broken. Add what just happened here.'),
      to || !s.ask ? undefined : who(),
      more(how),
      recorded && recording(recorded),
      ...(s.ask
        ? foot(broke ? 'Ask for a fix' : 'Ask', 'Asking…', a.request, 'You haven’t pressed Ask yet, so nobody has these words.')
        : [error(), h('div', { key: 'go', class: 'row end' }, m.nag && button('discard', 'Don’t keep them', a.discard, 'outline sm'), button('take', m.copied ? 'Copied' : 'Copy it', a.take, 'primary sm'))]),
      s.ask && recorded && h('div', { key: 'bigger', class: 'row more' }, button('take', m.copied ? 'Copied' : 'Copy it for a developer', a.take, 'outline sm')))
  }

  // ---- the lists ----

  const sheetHead = (title: string) => h('header', { key: 'head' }, h('h2', { key: 'h', id: 'sheet-h', tabIndex: -1 }, title), button('x', icon('x'), a.shut, 'icon quiet', 'Close'))
  const list = (key: string, ...kids: Kid[]) => h('ul', { key, role: 'list' }, ...kids)

  const wordsList = (): Kid[] => [
    sheetHead('Words on this page'),
    h('div', { key: 'body', class: 'body' }, soon(), h('p', { key: 'hint', class: 'hint lead' }, m.texts.length ? 'Choose one to change it.' : 'There are no words to change on this page.'),
      list('all', ...m.texts.map((el, i) => {
        const b = button('go', words(el).join(' · '), () => a.pick(el), 'go', undefined, [h('span', { class: 'hint' }, nameOf(el))])
        b.on.focusin = () => a.point(el)
        return h('li', { key: i }, b)
      }))),
  ]

  const ids = [...unsent(s).filter((c) => c.clash === null), ...asks(s).filter((x) => x.step === 'kept' && !m.going.has(x.id))].filter((c) => !m.skip.has(c.id)).map((c) => c.id)
  const tick = (id: number, name: string) => h('label', { key: 'tick', class: 'tick' }, h('input', { key: 'box', type: 'checkbox', checked: ids.includes(id), 'aria-label': `Send: ${name}`, on: { change: () => a.tick(id) } }))
  const where = (c: Change) => [c.route === location.pathname ? 'On this page' : pageName(c.route), c.cold && 'You’ll see it once it’s live', c.shared && 'Other places use this too'].filter(Boolean).join(' · ')
  const go = (c: Change) => button('go', say(c), () => a.show(c), 'go', undefined, [h('span', { class: 'hint' }, where(c))])

  const row = (c: Change): V => {
    const name = say(c)
    if (c.clash === null) return h('li', { key: c.id, class: 'item' }, tick(c.id, name), go(c), button('undo', 'Undo', () => a.undo(c.id), 'sm quiet', `Undo: ${name}`))
    return h('li', { key: c.id, class: 'item' }, h('span', { key: 'tick' }), go(c), c.clash ? undefined : button('undo', 'Undo', () => a.undo(c.id), 'sm quiet', `Undo: ${name}`),
      h('div', { key: 'meta', class: 'meta' }, h('p', { class: 'hint err' }, c.clash ? `This now says “${c.clash}” on the site.` : 'This part of the page has changed, so this can’t be sent.'),
        ...(c.clash ? [button('mine', 'Use mine', () => a.keep(c.id), 'outline sm', `Use mine: “${c.to}”`), button('theirs', 'Use theirs', () => a.undo(c.id), 'outline sm', `Use theirs: “${c.clash}”`)] : [])))
  }

  const by = (x: Ask) => ((s.harnesses?.length ?? 0) > 1 ? s.harnesses!.find((h) => h.id === x.by)?.name : undefined)
  const request = (x: Ask): V => {
    if (m.going.has(x.id)) return h('li', { key: x.id, class: 'item' }, h('span', { key: 'tick' }), h('p', { key: 'go', class: 'quiet' }, `Removed: ${x.text}`), button('putback', 'Put it back', () => a.putBack(x.id), 'sm outline', `Put it back: ${x.text}`))
    const remove = (word: string) => button('remove', word, () => a.remove(x.id), 'sm quiet', `${word}: ${x.text}`)
    const see = (cls: string) => away('try', a.look(x.id), 'Try it', `sm ${cls}`, `Try it: ${x.text}`)
    const nearly = () => button('reply', 'Nearly, but…', () => a.reply(x), 'outline sm', `Nearly, but… Ask for something different about: ${x.text}`)
    const can = x.seen || previews()
    const first = previews() ? 'Try it first. Then you can add it.' : 'You have to look at this before you can add it, and this browser can’t show it. Open the editor in Chrome or Edge, on a computer or an Android phone. It’s in your list there too.'
    const meta: Child[] = {
      working: () => [h('p', { class: 'hint' }, `${by(x) ? `${by(x)} is working on it.` : 'Working on it.'} ${x.after ? 'You keep the last result until then.' : 'You can carry on.'}`), remove('Stop')],
      ready: () => [x.note && h('p', { class: 'hint' }, x.note), !x.seen && h('p', { key: 'first', class: 'hint' }, first), previews() && see(x.seen ? 'outline' : 'primary'), can && button('accept', 'Add to my changes', () => a.accept(x.id), x.seen ? 'primary sm' : 'primary dim sm', `Add to my changes: ${x.text}`), x.seen && nearly(), remove('Remove')],
      kept: () => [h('p', { class: 'hint' }, 'You’ll see it here once it’s live.'), previews() && see('outline'), nearly(), remove('Remove')],
      failed: () => [h('p', { class: 'hint err' }, `That didn’t work. ${x.note}`), remove('Remove')],
    }[x.step]()
    return h('li', { key: x.id, class: 'item' }, x.step === 'kept' ? tick(x.id, x.text) : h('span', { key: 'tick', class: 'tick' }, icon('spark')), h('p', { key: 'go' }, x.text, ...(x.replies ?? []).map((r) => h('span', { class: 'hint then' }, `Then: ${r}`))), h('div', { key: 'meta', class: 'meta' }, ...meta))
  }

  const sent = (x: State['sends'][number]): V => {
    const mine: { id: number; text: string }[] = [...s.changes.filter((c) => c.sent === x.id).map((c) => ({ id: c.id, text: say(c) })), ...(s.asks ?? []).filter((q) => q.sent === x.id).map((q) => ({ id: q.id, text: q.text }))]
    const plain = x.items?.length ? x.items : [`${x.count} ${x.count === 1 ? 'change' : 'changes'}`]
    return h('li', { key: x.id, class: 'sent' }, h('p', { key: 'when', class: 'hint' }, `Sent ${day(x.at)}`), x.url ? h('a', { key: 'url', class: 'hint', href: x.url, target: '_blank', rel: 'noopener' }, 'See it on GitHub') : undefined,
      list('items', ...(mine.length ? mine.map((t) => h('li', { key: t.id }, h('p', { key: 'text' }, t.text), a.back && button('back', 'Take back', () => a.back!(t.id), 'sm quiet', `Take back: ${t.text}`))) : plain.map((t) => h('li', {}, h('p', {}, t))))))
  }

  const changesList = (): Kid[] => {
    const [open, asked_, out] = [unsent(s), asks(s), s.sends.filter((x) => !x.live)]
    const any = open.length + asked_.filter((x) => x.step === 'kept' && !m.going.has(x.id)).length
    const label = `Send ${ids.length || ''}`.trim()
    const send = !ids.length || a.send ? button('send', label, () => (ids.length ? a.send!(ids) : a.nothing()), ids.length ? 'primary' : 'primary dim') : s.send ? away('send', `${s.send}?pick=${ids.join(',')}`, label, 'primary') : undefined
    return [
      sheetHead('Changes'),
      h('div', { key: 'body', class: 'body' }, soon(), error(),
        open.length || asked_.length ? h('p', { key: 'hint', class: 'hint lead' }, 'Only you see these until you send them.') : h('p', { key: 'empty', class: 'empty' }, 'Nothing yet. Changes you make are kept here until you send them.'),
        open.length || asked_.length ? list('open', ...asked_.map(request), ...open.map(row)) : undefined,
        ...(out.length ? [h('h3', { key: 'waiting', class: 'group' }, 'Waiting for a developer'), list('sent', ...out.map(sent))] : []),
        s.local && h('div', { key: 'tally' }, h('h3', { class: 'group' }, 'Your test so far'), h('p', { class: 'hint' }, a.results().replaceAll('\n', ' · ')), h('div', { class: 'row' }, button('copy', m.copied ? 'Copied' : 'Copy results', a.copy, 'sm outline')))),
      ...(any && (a.send || s.send) ? [h('footer', { key: 'foot' }, h('p', { key: 'hint', class: 'hint' }, ids.length ? 'A developer checks these before they go live.' : 'Tick at least one to send it.'), send)] : []),
    ]
  }

  const card = (): V => {
    const n = unsent(s).length + asks(s).filter((x) => x.step === 'kept').length
    const lost = [...unsaved(m.picked), m.asking && m.draft.trim()].filter((x): x is string => !!x)
    return h('div', { key: 'card', class: 'float card', role: 'alertdialog', 'aria-labelledby': 'card-h', 'aria-describedby': 'card-p' },
      h('h2', { key: 'h', id: 'card-h', tabIndex: -1 }, 'You’ve been signed out'),
      h('p', { key: 'p', id: 'card-p' }, n === 0 ? 'Nothing was waiting to be sent.' : n === 1 ? 'Your change is saved.' : `Your ${n} changes are saved.`),
      // Still theirs to copy.
      ...(lost.length ? [h('p', { key: 'lost' }, 'These words weren’t saved yet:'), ...lost.map((t, i) => h('p', { key: `lost${i}`, class: 'data' }, t))] : []),
      h('div', { key: 'row', class: 'row' }, s.home ? away('home', s.home, 'Sign in again', 'primary') : undefined, button('normal', 'Show the normal site', a.normal, 'outline')))
  }

  const sheet = (...kids: Kid[]) =>
    h('dialog', { key: 'sheet', class: 'sheet', 'aria-labelledby': 'sheet-h', on: {
      cancel: (_, e) => (e.preventDefault(), a.shut()),
      // A phone may close it without asking.
      close: (el) => m.open && !el.open && a.shut(),
      click: (el, e) => {
        // A press beside the list lands on the dialog itself.
        const [r, p] = [el.getBoundingClientRect(), e as MouseEvent]
        if (e.composedPath()[0] === el && (p.clientX < r.left || p.clientX > r.right || p.clientY < r.top || p.clientY > r.bottom)) a.shut()
      },
    } }, ...kids)
  const boxes = [h('div', { key: 'hover', class: 'box hover' }), h('div', { key: 'sel', class: 'box sel' })]
  if (m.out) return [...boxes, aloud(true), card(), sheet()]
  const pop = m.open ? undefined : m.asking ? askBox(m.asking) : m.picked ? box(m.picked) : undefined
  const msg = m.open || pop ? undefined : toast()
  return [...boxes, aloud(!m.open), bar(), ...(msg ? [msg] : []), ...(pop ? [pop] : []), sheet(aloud(!!m.open), ...(m.open === 'words' ? wordsList() : m.open ? changesList() : []))]
}

export const changed = (c: Change) => (c.cold ? 'Changed. It can’t show here yet: you’ll see it once it’s live.' : 'Changed. Only you can see it until you send it.')
export const asked = (x: Ask) => (x.step === 'ready' ? `Ready to look at: ${x.text}` : x.step === 'failed' ? `That didn’t work: ${x.text}` : `Working on it: ${x.text}`)
