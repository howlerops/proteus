import { Clock } from './clock.ts'
import { render } from './dom.ts'
import { Gone, Said } from './http.ts'
import { layer } from './layer.ts'
import { dark, kind, linkOf, looksLike, nameOf, spot, why, words } from './page.ts'
import { report, sameAs, vocabulary } from './report.ts'
import { css } from './style.ts'
import { Tally } from './tally.ts'
import type { Change, Edit, Entry, Runtime, State, Transport } from './types.ts'
import { type Acts, type Asking, asked, asks, changed, type Model, type Picked, typedIn, unsaved, views } from './views.ts'

/** How long something removed can be put back. */
const REGRET = 8000
/** How long an app gets to ask again by itself for something that failed, before anyone is told. */
const AGAIN = 8000
const sleep = (ms: number) => new Promise<undefined>((ok) => setTimeout(ok, ms))
const kept = {
  get(k: string): string | null {
    try {
      return sessionStorage.getItem(k)
    } catch {
      return null
    }
  },
  /** False where the browser keeps nothing. */
  set(k: string, v: string | undefined): boolean {
    try {
      if (v === undefined) sessionStorage.removeItem(k)
      else sessionStorage.setItem(k, v)
      return true
    } catch {
      return false
    }
  },
}

export function start(runtime: Runtime, gate: Transport): void {
  const host = document.createElement('live-edit')
  host.lang = 'en'
  host.dir = 'ltr'
  const shadow = host.attachShadow({ mode: 'open' })
  const sheetCss = new CSSStyleSheet()
  sheetCss.replaceSync(css)
  shadow.adoptedStyleSheets = [sheetCss]
  const root = document.createElement('div')
  root.className = 'root'
  shadow.append(root)

  const clock = new Clock()
  const tally = new Tally()
  const m = {
    on: false, busy: false, out: false, draft: '', nag: false, soon: false, fixed: true, copied: false,
    going: new Map<number, ReturnType<typeof setTimeout>>(), skip: new Set<number>(), read: new Set<number>(), texts: [], told: { text: '', key: 0 },
  } as unknown as Model
  /** Taken off the page for good. */
  let left = false
  let hover: Element | undefined
  let applied = -1
  /** What had the focus before something of ours opened. */
  let opener: HTMLElement | undefined
  let worked = 0
  let count = 0
  /** A link is being followed from a box. */
  let going = false

  const editing = () => m.on && !m.out && !left
  const phone = () => innerWidth <= 600
  const find = (id?: number | null) => m.state.changes.find((c) => c.id === id)
  const part = (s: string) => shadow.querySelector<HTMLElement>(s)
  let hush: ReturnType<typeof setTimeout> | undefined
  /** For screen readers. Old news doesn't stay around to be come across later. */
  const tell = (text: string) => {
    m.told = { text, key: ++count }
    clearTimeout(hush)
    if (text) hush = setTimeout(() => (tell(''), draw()), 5000)
  }
  const fail = (text: string, at?: number) => void (m.note = { text, key: ++count, ...(at === undefined ? {} : { at }) })

  // ---- the sign-in ----

  let end: ReturnType<typeof setTimeout> | undefined
  let poll: ReturnType<typeof setTimeout> | undefined
  const quiet = () => {
    for (const t of [end, poll, hush]) clearTimeout(t)
    for (const t of m.going.values()) clearTimeout(t)
    m.going.clear()
  }
  /** Back to the page everyone gets. Once only: a cache that ignores the rules could send this one again. */
  const leave = () => {
    left = true
    m.on = false
    quiet()
    above.stop()
    host.remove()
    if (!kept.get('live-edit-left') && kept.set('live-edit-left', '1')) location.reload()
  }
  /** The sign-in ran out, which is nobody's decision. Every way to edit goes, and a card says what happened. */
  const ranOut = () => {
    if (m.out || left) return
    const mine = m.on || !!shadow.activeElement
    m.out = true
    hover = undefined
    quiet()
    draw()
    if (mine) part('#card-h')?.focus({ preventScroll: true })
  }
  /** The gate no longer knows this page. Ended before its time means someone ended it. */
  const ended = () => void (left || m.out || (clock.ranOut() ? ranOut() : leave()))
  const failed = (e: unknown, at?: number) => {
    if (e instanceof Gone) ended()
    else fail(e instanceof Error && e.name === 'Error' && e.message ? e.message : 'Something went wrong, and nothing changed.', at)
  }
  const arm = () => {
    clearTimeout(end)
    const next = clock.next()
    if (next === undefined || left || m.out) return
    const last = clock.soon()
    end = setTimeout(async () => {
      if (!last) return void refresh(true).then(() => (clock.soon() && tell('You’ll be signed out soon.'), draw(), arm()))
      // Work in another window may have put it off. If the gate can't say so at once, it's over.
      const sent = Date.now()
      const s = await Promise.race([gate.state(true).catch(() => undefined), sleep(3000)])
      if (s?.left) took(s, sent, false), draw()
      else ranOut()
    }, next)
  }
  const timing = (s: State, sent: number, work: boolean) => {
    clock.took(s, sent, work)
    if (work) worked = Date.now()
    m.fixed = clock.fixed
    m.soon = clock.soon()
    arm()
  }
  const watchGone = () => void gate.gone?.().then(ended)
  /** Signed in again in another window: carries on with what was open and typed. */
  const revive = async () => {
    const sent = Date.now()
    const s = await gate.state(true).catch(() => undefined)
    if (!s || !m.out || left) return
    if (s.name !== m.state.name) return location.reload()
    m.out = false
    took(s, sent, false)
    await patch().catch(() => {})
    watchGone()
    draw()
  }

  // ---- what the gate knows ----

  const took = (next: State, sent: number, work = true) => {
    const before = asks(m.state ?? next)
    m.state = next
    for (const a of asks(next)) {
      if (a.step !== 'ready' && a.step !== 'failed') continue
      if (before.find((b) => b.id === a.id)?.step !== 'working' || m.going.has(a.id)) continue
      m.latest = { ask: a.id }
      tell(asked(a))
    }
    timing(next, sent, work)
    look()
  }
  const gets = async (f: () => Promise<State>) => {
    const sent = Date.now()
    took(await f(), sent)
  }
  const patch = async () => {
    await gate.patch(m.without)
    applied = m.state.version
  }
  /** One thing at a time. `silent` is for what nobody just asked for. */
  const work = async (f: () => Promise<void>, silent = false): Promise<boolean> => {
    if (m.busy || m.out || left) return false
    m.busy = true
    if (!silent) m.note = undefined, m.nag = false
    draw()
    let ok = true
    try {
      await f()
    } catch (e) {
      ok = false
      failed(e)
    }
    m.busy = false
    draw()
    return ok
  }
  // Sent, undone or answered in another window.
  const refresh = async (watching = false) => {
    if (m.busy || left || m.out) return
    const sent = Date.now()
    let next: State
    try {
      next = await gate.state(watching)
    } catch (e) {
      return void (e instanceof Gone && ended())
    }
    // Something newer is on its way.
    if (m.busy || left || m.out) return
    took(next, sent, !watching)
    if (applied !== next.version && m.without === undefined) await patch().catch(() => {})
    draw()
  }
  /** Looks again every so often while a request is being worked on. */
  const look = () => {
    clearTimeout(poll)
    if (asks(m.state).some((a) => a.step === 'working')) poll = setTimeout(() => void refresh(true).then(look), document.hidden ? 15_000 : 1500)
  }

  // ---- taps on the page ----

  /** The nearest thing at this spot with words or a place in the source. A library's own elements have no mark. */
  const target = (e: Event): HTMLElement | undefined => {
    const at = e.composedPath()[0]
    if (!(at instanceof Element) || at.getRootNode() !== document) return
    for (let el: Element | null = at; el && el !== document.body; el = el.parentElement) {
      if (el instanceof HTMLElement && (el.dataset.le || words(el).length) && runtime.trace(el).length) return el
    }
  }
  const mine = (e: Event) => e.composedPath().includes(host)
  const marked = (mark?: string) => (mark ? [...document.querySelectorAll<HTMLElement>(`[data-le="${CSS.escape(mark)}"]`)] : [])
  /** Every text on the page that can be tapped, for whoever can't tap. */
  const texts = () =>
    [...document.querySelectorAll<HTMLElement>('body *')].filter((el) => el !== host && el instanceof HTMLElement && words(el).length > 0 && el.getBoundingClientRect().width > 0 && !el.matches('script, style, noscript') && runtime.trace(el).length > 0)

  /** Leaves a box, unless there are words in it that would be lost. Then it stays, and says so. */
  const leaveBox = (): boolean => {
    if (!unsaved(m.picked).length && !(m.asking && m.draft.trim() && !m.copied)) return true
    m.nag = true
    m.note = undefined
    draw()
    focusField()
    return false
  }
  const focusField = (at?: number) => {
    const i = at ?? m.picked?.info.texts.findIndex((t, i) => typedIn(m.picked!, i) !== undefined && typedIn(m.picked!, i) !== t.text)
    ;(part(`#f${m.asking ? '' : i}`) ?? part('.pop textarea'))?.focus({ preventScroll: true })
  }
  /** A box starts at its heading where a field would bring up a keyboard over half the screen. */
  const focusBox = () => {
    const field = phone() || matchMedia('(pointer: coarse)').matches ? undefined : part('.pop textarea')
    ;(field ?? part('#box-h'))?.focus({ preventScroll: true })
  }
  /** Scrolls the page so that the thing shows above whatever covers the bottom of the screen. */
  const bring = (el: Element) => {
    el.scrollIntoView({ block: 'center', behavior: 'instant' })
    const cover = phone() ? part('.pop, .toast')?.getBoundingClientRect().top : undefined
    if (cover === undefined) return
    const r = el.getBoundingClientRect()
    let over = Math.min(r.bottom + 12 - cover, r.top - 12)
    for (let a = el.parentElement; a && over > 1; a = a.parentElement) {
      const from = el.getBoundingClientRect().top
      a.scrollBy({ top: over, behavior: 'instant' })
      over -= from - el.getBoundingClientRect().top
    }
  }

  let picking = 0
  const pick = async (el: HTMLElement) => {
    if (m.busy || !leaveBox()) return
    const turn = ++picking
    // Where to go back to: what was pressed if it can hold the focus, or the toolbar.
    opener = shadow.activeElement?.closest('.sheet') ? part('.bar [aria-label^=Words]') ?? undefined : el.tabIndex >= 0 ? el : undefined
    hover = undefined
    m.open = m.showing = undefined
    try {
      if (m.without !== undefined) {
        m.without = undefined
        await patch()
      }
      const [marks, sent] = [runtime.trace(el), Date.now()]
      const info = await gate.inspect(marks, words(el))
      if (info.state) timing(info.state, sent, true)
      // Another tap came first, or they went on typing in the box that was open.
      if (turn !== picking || !editing() || !leaveBox()) return
      m.picked = { el, marks, info, route: location.pathname, drafts: new Map(), kinds: info.texts.map((t) => kind(el, t.text)), whys: info.texts.map((t) => (t.state === 'words' ? '' : why(el, t))) }
      m.asking = m.note = undefined
      m.nag = false
      if (part('.pop')) part('.pop')!.scrollTop = 0
      tally.tapped(info.texts)
    } catch (e) {
      m.picked = undefined
      failed(e)
    }
    draw()
    if (!m.picked || !editing()) return
    if (phone()) bring(el)
    place()
    focusBox()
  }
  const block = (e: Event) => {
    if (!editing() || mine(e) || going) return
    e.preventDefault()
    e.stopImmediatePropagation()
  }
  for (const t of ['mousedown', 'mouseup', 'dblclick', 'auxclick', 'submit', 'dragstart']) addEventListener(t, block, true)
  // Left to scroll and pinch as usual: only the app is kept from seeing them.
  for (const t of ['pointerdown', 'touchstart', 'touchend']) addEventListener(t, (e) => editing() && !mine(e) && e.stopImmediatePropagation(), { capture: true, passive: true })
  addEventListener('click', (e) => {
    if (!editing() || mine(e) || going) return
    block(e)
    const el = target(e)
    if (el) void pick(el)
    else acts.close()
  }, true)
  // A switched-off button gets no click, but its label can still need fixing.
  addEventListener('pointerup', (e) => {
    if (!editing() || mine(e)) return
    const el = target(e)
    if (el?.matches(':disabled')) void pick(el)
    e.stopImmediatePropagation()
  }, true)
  const over = (el: Element | undefined) => {
    if (el === hover) return
    hover = el
    place()
  }
  const boxed = () => m.picked || m.asking || m.open || m.showing
  addEventListener('pointermove', (e) => editing() && e.pointerType !== 'touch' && !m.open && !m.showing && over(!boxed() && !mine(e) ? target(e) : undefined), { capture: true, passive: true })
  // The same outline for whoever gets there with the keyboard.
  addEventListener('focusin', (e) => editing() && !boxed() && !mine(e) && over(target(e)), true)
  addEventListener('keydown', (e) => {
    // In the middle of writing Japanese or Chinese, Escape is for that.
    if (e.key !== 'Escape' || e.isComposing || m.out || left) return
    if (m.open) acts.shut()
    else if (m.picked || m.asking) acts.close()
    else if (m.showing) acts.again()
    // Nothing of ours is open, so it's the app's.
    else return
    e.preventDefault()
    e.stopImmediatePropagation()
  }, true)

  // ---- what goes wrong on the page ----

  const rec = runtime.recorder
  /** Said once each, however often it happens. */
  const heard = new Set<string>()
  const hear = (e: Entry) => {
    if (!m.state?.errors || left) return
    const key = e.kind === 'error' ? `${e.error.name} ${e.error.message.replace(/\d+/g, '0')}` : e.kind === 'asked' ? `${e.method} ${e.to.pathname} ${e.status} ${e.body?.slice(0, 200)}` : ''
    if (!key || heard.has(key)) return
    const say = () => {
      if (left || m.out || heard.has(key)) return
      if (e.kind === 'asked' && rec!.all().some((x) => x.at > e.at && x.kind === 'asked' && !x.bad && x.status && sameAs(rec!, x, e))) return
      heard.add(key)
      // An error says more than the request it came from.
      if (m.problem?.kind !== 'error' || e.kind === 'error') m.problem = e
      if (!boxed()) tell('Something went wrong on this page.')
      draw()
    }
    if (e.kind === 'error') say()
    else setTimeout(say, AGAIN)
  }
  /** Puts together what would go along. The box is open meanwhile, and says so. */
  const gather = async (a: Asking) => {
    a.recorded = 'soon'
    draw()
    // Now, before reading the app's scripts adds anything to it.
    const all = rec!.all()
    let made: Asking['recorded']
    try {
      made = report(rec!, all, await vocabulary(), a.error)
    } catch {
      // Their own words still do some good without it.
    }
    if (m.asking !== a || a.recorded !== 'soon') return
    a.recorded = made
    if (!made) fail('What happened couldn’t be put together. You can still ask, in your own words.')
    draw()
  }

  // ---- doing things ----

  /** Did the page really change the way it was asked to? */
  const shows = async (p: Picked, test: (el: HTMLElement) => boolean): Promise<boolean> => {
    for (const wait of [0, 30, 100, 400]) {
      await sleep(wait)
      if ((p.el.isConnected && test(p.el)) || marked(p.marks[0]).some(test)) return true
    }
    return false
  }
  // Marks of changed things, to find them again. They only mean something in this build.
  const places = () => {
    try {
      const all = JSON.parse(kept.get('live-edit-places') ?? '{}') as { build?: string; at?: Record<number, string> }
      if (all.build === runtime.build()) return { build: all.build, at: all.at ?? {} }
    } catch {}
    return { build: runtime.build(), at: {} as Record<number, string> }
  }
  /** Makes a change and shows it. One that does nothing on the page is taken back. */
  const change = async (p: Picked, edit: Edit, accepted: () => void, test: (el: HTMLElement) => boolean, sorry: () => string) => {
    const [began, sent] = [performance.now(), Date.now()]
    // Only words from the code. What a record says must not end up in a request to a developer.
    const label = edit.kind === 'look' ? (p.info.texts.find((t) => t.state === 'words')?.text ?? nameOf(p.el)).slice(0, 80) : undefined
    const done = await gate.change(edit, p.route, m.state.version, label)
    took(done.state, sent)
    accepted()
    await patch()
    const c = find(done.id)
    m.latest = c && { change: c.id }
    if (!c) return
    if (p.marks[0]) {
      const all = places()
      all.at[c.id] = p.marks[0]
      kept.set('live-edit-places', JSON.stringify(all))
    }
    tell(changed(c))
    if (c.cold) return
    if (await shows(p, test)) return tally.changed(performance.now() - began)
    await gets(() => gate.undo(c.id))
    await patch()
    m.latest = undefined
    throw new Said(sorry())
  }
  const complain = (at: number, text: string) => {
    m.nag = false
    fail(text, at)
    draw()
    focusField(at)
  }
  const save = async () => {
    const p = m.picked!
    const edits: { i: number; to: string }[] = []
    for (const [i, t] of p.info.texts.entries()) {
      if (t.state !== 'words') continue
      const to = typedIn(p, i) ?? t.text
      if (!to) return complain(i, 'There are no words here yet. Type what it should say.')
      if (to !== t.text) edits.push({ i, to })
    }
    if (!edits.length) return complain(p.info.texts.findIndex((t) => t.state === 'words'), 'These are the words it has now. Type new ones, then press Change.')
    let at = 0
    const ok = await work(async () => {
      m.without = undefined
      for (const { i, to } of edits) {
        at = i
        const t = p.info.texts[i]!
        if (t.state !== 'words') continue
        const from = t.text
        const accepted = () => {
          t.text = to
          p.drafts.delete(i)
        }
        await change(p, { kind: 'words', at: t.at, from, to }, accepted, (x) => words(x).includes(to), () => {
          t.text = from
          p.drafts.set(i, to)
          return 'That didn’t work here, so nothing changed. A developer can do it.'
        })
      }
      m.picked = undefined
    })
    if (ok || !m.note || m.picked !== p) return
    m.note.at = at
    draw()
    focusField(at)
  }
  const style = (look: string, to: string | null, now: string) => {
    const p = m.picked!
    if (!p.info.lookAt) return
    void work(async () => {
      m.without = undefined
      const before = new Map([p.el, ...marked(p.marks[0])].map((x) => [x, looksLike(x)]))
      let there = false
      const test = (x: HTMLElement) => x.classList.contains(now) === (to !== null) && (there = true) && looksLike(x) !== (before.get(x) ?? before.get(p.el))
      await change(p, { kind: 'look', at: p.info.lookAt!, look, from: null, to }, () => {}, test, () =>
        there ? 'That style makes no difference here, so nothing changed.' : 'That didn’t work here, so nothing changed. A developer can do it.')
      // The words, and whatever is typed over them, stay as they are.
      p.info = { ...(await gate.inspect(p.marks, words(p.el))), texts: p.info.texts }
    })
  }
  /** Marks of what is on screen now, in order. The gate looks up what the source says there. */
  const seen = () =>
    [...document.querySelectorAll<HTMLElement>('[data-le]')]
      .filter((el) => {
        const r = el.getBoundingClientRect()
        return r.width > 0 && r.bottom > 0 && r.top < innerHeight && (words(el).length || el.matches('input, select, textarea, img'))
      })
      .slice(0, 400)
      .map((el) => el.dataset.le!)

  /** Where a change is on the page as it is now. */
  const whereIs = (c: Change): HTMLElement | undefined => {
    const said = c.look ? c.label : m.without === c.id ? c.from : c.to
    const has = (el: HTMLElement) => !!said && words(el).includes(said.replace(/\s+/g, ' ').trim())
    const all = marked(places().at[c.id])
    return all.find(has) ?? all[0] ?? [...document.querySelectorAll<HTMLElement>('[data-le]')].find(has)
  }
  const show = async (c: Change) => {
    m.open = undefined
    m.showing = { id: c.id, found: undefined }
    hover = undefined
    let el = whereIs(c)
    draw()
    part('.toast .primary')?.focus({ preventScroll: true })
    if (!el && c.route !== location.pathname && /^\/(?!\/)/.test(c.route)) {
      const marks = () => [...document.querySelectorAll<HTMLElement>('[data-le]')].map((x) => x.dataset.le).join()
      const was = marks()
      // Most apps move to another page by themselves when the address changes.
      history.pushState(null, '', c.route)
      dispatchEvent(new PopStateEvent('popstate', { state: null }))
      for (let t = 0; t < 1500 && !el; t += 50) {
        await sleep(50)
        el = whereIs(c)
      }
      if (!el && marks() === was && m.showing?.id === c.id && kept.set('live-edit-show', String(c.id))) return location.reload()
    }
    if (m.showing?.id !== c.id || !editing()) return
    m.showing = { id: c.id, found: !!el }
    hover = el
    draw()
    if (el) bring(el)
    place()
  }

  const acts: Acts = {
    start() {
      m.on = true
      draw()
    },
    stop() {
      if (!leaveBox()) return
      m.on = false
      m.picked = m.asking = m.showing = m.note = undefined
      hover = undefined
      if (m.without === undefined) return draw()
      m.without = undefined
      void work(patch)
    },
    list(which) {
      if (!leaveBox()) return
      const from = shadow.activeElement as HTMLElement | null
      m.picked = m.asking = m.showing = m.note = hover = undefined
      if (which === 'words') m.texts = texts()
      else for (const a of asks(m.state)) if (a.step === 'failed') m.read.add(a.id)
      tell('')
      m.open = which
      draw()
      opener = from ?? undefined
      part('#sheet-h')?.focus({ preventScroll: true })
    },
    shut() {
      m.open = m.note = undefined
      hover = undefined
      if (m.without === undefined) return draw()
      m.without = undefined
      void work(patch)
    },
    close() {
      if (!leaveBox()) return
      if (m.asking && m.copied) m.draft = ''
      m.picked = m.asking = m.note = undefined
      draw()
    },
    ask(about) {
      if (!leaveBox()) return
      const from = shadow.activeElement?.closest<HTMLElement>('.bar button')
      if (from) opener = from
      m.asking = about ? { marks: about.marks, about: `this ${nameOf(about.el).toLowerCase()}` } : { marks: [], about: 'this page' }
      m.picked = m.note = m.showing = undefined
      draw()
      focusBox()
    },
    reply(to) {
      m.asking = { marks: [], about: '', to }
      m.open = m.note = undefined
      draw()
      opener = part('.bar button') ?? undefined
      focusBox()
    },
    follow(el, to) {
      if (!leaveBox()) return
      const link = linkOf(el)
      // The page moved it under them. The box says where it leads now.
      if (link?.href !== to) return draw()
      m.picked = m.note = hover = undefined
      draw()
      // A page that loads from scratch starts with editing on. Most apps move there without loading one.
      kept.set('live-edit-on', '1')
      setTimeout(() => kept.set('live-edit-on', undefined), 10_000)
      // The app's own way of following it, as if it had been pressed without us.
      going = true
      if (link.isConnected) link.click()
      else location.assign(link.href)
      going = false
    },
    nothing() {
      fail('Tick at least one change first.')
      draw()
    },
    typed(i, text) {
      if (i === undefined) m.draft = text, m.copied = false
      else m.picked?.drafts.set(i, text)
      m.nag = false
      m.note = undefined
      draw()
      // Someone writing is someone at work. An open page isn't.
      if (Date.now() - worked > 60_000) {
        worked = Date.now()
        void refresh()
      }
    },
    save: () => void save(),
    style,
    fix() {
      if (!m.problem || !leaveBox()) return
      const a: Asking = { marks: [], about: '', error: m.problem }
      opener = part('.bar button') ?? undefined
      m.asking = a
      m.copied = false
      m.picked = m.note = m.showing = undefined
      void gather(a)
      focusBox()
    },
    along() {
      const a = m.asking!
      m.copied = false
      if (!a.recorded) return void gather(a)
      a.recorded = undefined
      draw()
    },
    take() {
      const a = m.asking!
      if (!a.recorded || a.recorded === 'soon') return
      const text = gate.report!(m.draft.trim(), a.error?.route ?? location.pathname, a.recorded.text)
      void work(async () => {
        // Handed over at once, because some browsers only let a press copy something, and this takes a moment.
        if (globalThis.ClipboardItem) await navigator.clipboard.write([new ClipboardItem({ 'text/plain': text.then((t) => new Blob([t], { type: 'text/plain' })) })])
        else await navigator.clipboard.writeText(await text)
        m.copied = true
        if (a.error === m.problem) m.problem = undefined
        tell('Copied.')
      })
    },
    ignore() {
      m.problem = undefined
      draw()
    },
    by(id) {
      m.by = id
      kept.set('live-edit-by', id)
      draw()
    },
    request() {
      const a = m.asking!
      const along = a.recorded
      // They may have gone on to another page since.
      const here = !a.error || a.error.route === location.pathname
      if (along === 'soon') return complain(0, 'One moment: this is still looking at what happened.')
      const text = m.draft.trim() || (a.error && along ? 'Fix what went wrong on this page' : '')
      if (!text) return complain(0, m.asking!.to ? 'There are no words here yet. Say what should be different.' : 'There are no words here yet. Say what you would like.')
      void work(async () => {
        await gets(() => gate.ask!(text, a.error?.route ?? location.pathname, a.marks, here ? seen() : [], { after: a.to?.id, by: a.to ? undefined : m.by, report: along?.text }))
        if (a.error && a.error === m.problem) m.problem = undefined
        m.asking = m.latest = undefined
        m.draft = ''
        tell('Working on it. You can carry on.')
      }).then((ok) => ok || !m.asking || focusField())
    },
    discard() {
      if (m.asking) m.draft = ''
      m.picked?.drafts.clear()
      m.nag = false
      acts.close()
    },
    dismiss() {
      m.note = undefined
      draw()
    },
    label() {
      tally.missed()
      acts.close()
    },
    peek: (id) =>
      void work(async () => {
        m.without = m.without === id ? undefined : id
        await gate.patch(m.without)
        tell(m.without === id ? 'This is how it was before.' : 'This is how it is now.')
      }),
    undo: (id) =>
      void work(async () => {
        if (m.without === id) m.without = undefined
        await gets(() => gate.undo(id))
        if (m.latest && 'change' in m.latest && m.latest.change === id) m.latest = undefined
        tell('It’s back to what it was.')
        await patch()
      }),
    keep: (id) =>
      void work(async () => {
        await gets(() => gate.keep(id))
        await patch()
      }),
    show: (c) => void show(c),
    again() {
      const id = m.showing?.id
      const back = m.without !== undefined
      m.showing = m.without = hover = undefined
      const from = opener
      acts.list('changes')
      opener = from
      shadow.querySelectorAll<HTMLElement>('.item .go').forEach((b, i) => m.state.changes.filter((c) => !c.sent)[i]?.id === id && b.focus())
      if (back) void work(patch)
    },
    tick(id) {
      if (!m.skip.delete(id)) m.skip.add(id)
      m.note = undefined
      draw()
    },
    accept: (id) => void work(() => gets(() => gate.accept!(id))),
    remove(id) {
      const go = () => {
        // Something else is being done. This can wait.
        if (m.busy) return void m.going.set(id, setTimeout(go, 500))
        void work(() => gets(() => gate.drop!(id)), true).then(() => (m.going.delete(id), draw()))
      }
      m.going.set(id, setTimeout(go, REGRET))
      tell('Removed. You can put it back for a few seconds.')
      draw()
    },
    putBack(id) {
      clearTimeout(m.going.get(id))
      m.going.delete(id)
      draw()
    },
    pick: (el) => void pick(el),
    point(el) {
      if (!phone()) el.scrollIntoView({ block: 'center', behavior: 'instant' })
      over(el)
    },
    stay: () => void refresh(),
    normal: () => location.reload(),
    copy: () => void navigator.clipboard.writeText(tally.text()).then(() => ((m.copied = true), draw())),
    sized() {
      place()
      if (phone() && m.picked) bring(m.picked.el)
    },
    look: (id) => gate.look!(id),
    results: () => tally.text(),
  }
  if (gate.send)
    acts.send = (ids) => {
      acts.shut()
      gate.send!(ids)
    }
  if (gate.back)
    acts.back = (id) =>
      void work(async () => {
        await gets(() => gate.back!(id))
        await patch()
        m.note = { text: 'Taken off your list. The developer can still see it, so tell them too.', key: ++count, calm: true }
      })

  // ---- drawing ----

  const CONTROLS = 'a, button, input, textarea, summary'
  const focus = (el: HTMLElement | null | undefined) => {
    if (!el?.isConnected) return false
    el.focus({ preventScroll: true })
    return shadow.activeElement === el || document.activeElement === el
  }
  function draw() {
    if (left || !m.state) return
    m.soon = clock.soon()
    if (rec) rec.presses = !m.on
    host.toggleAttribute('data-dark', dark())
    const had = shadow.activeElement as HTMLElement | null
    const around = had?.closest<HTMLElement>('.sheet, .pop, .toast, .bar, .card')
    const row = had?.closest('li')
    const order = [...(around?.querySelectorAll<HTMLElement>(CONTROLS) ?? [])]
    const sheet = part('.sheet') as HTMLDialogElement | null
    const listing = m.open && !m.out
    if (!listing && sheet?.open) sheet.close()
    render(root, views(m, acts))
    root.classList.toggle('popped', !!part('.pop'))
    const next = part('.sheet') as HTMLDialogElement
    if (listing && !next.open) next.showModal()
    const scrolled = part('.pop')
    const at = scrolled?.scrollTop ?? 0
    for (const a of shadow.querySelectorAll('textarea')) {
      a.style.height = 'auto'
      a.style.height = `${a.scrollHeight + 2}px`
    }
    if (scrolled) scrolled.scrollTop = at
    place()
    if (!had || shadow.activeElement === had || focus(had)) return
    // What had the focus is gone: on to what came after it, or else back to where they came from.
    const i = order.indexOf(had)
    const near = around?.isConnected && !(around === next && !next.open) ? [...(row?.isConnected ? row.querySelectorAll<HTMLElement>(CONTROLS) : []), ...order.slice(i + 1), ...order.slice(0, Math.max(0, i)).reverse(), around.querySelector('h2')] : []
    const to = opener
    if (near.some(focus) || focus(to)) return
    void (focus(part('.pop h2')) || focus(part('.toast button')) || focus(part('.bar button')))
  }

  function place() {
    const el = m.picked && (m.picked.el.isConnected ? m.picked.el : marked(m.picked.marks[0])[0])
    for (const [box, at] of [[part('.hover'), hover], [part('.sel'), m.open || m.out ? undefined : el]] as const) {
      if (!box) continue
      const r = at?.isConnected ? at.getBoundingClientRect() : undefined
      box.hidden = !r
      if (r) Object.assign(box.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px` })
    }
    const pop = part('.pop')
    if (!pop) return
    if (phone()) {
      // Sits on top of the on-screen keyboard, in what it leaves of the screen. Someone who zoomed in with two fingers has none.
      const v = visualViewport && visualViewport.scale < 1.01 ? visualViewport : undefined
      const keys = v ? Math.max(0, innerHeight - v.height - v.offsetTop) : 0
      const room = v?.height ?? innerHeight
      Object.assign(pop.style, { left: '', top: '', bottom: `${keys}px`, maxHeight: `${room < 500 ? room - 12 : room * 0.62}px` })
      return
    }
    const tall = Math.min(480, pop.scrollHeight + 2)
    const at = el ? spot(el.getBoundingClientRect(), pop.offsetWidth, tall, { width: innerWidth, height: innerHeight }) : { left: Math.max(12, innerWidth / 2 - 160), top: Math.max(12, innerHeight - tall - 80), height: Math.min(tall, innerHeight - 24) }
    Object.assign(pop.style, { left: `${at.left}px`, top: `${at.top}px`, bottom: '', maxHeight: `${at.height}px` })
  }

  addEventListener('scroll', place, { capture: true, passive: true })
  addEventListener('resize', place)
  for (const t of ['resize', 'scroll']) visualViewport?.addEventListener(t, place)
  const again = () => void (m.out ? revive() : refresh())
  document.addEventListener('visibilitychange', () => document.visibilityState === 'visible' && m.state && again())
  // Back from looking at a result in a window beside this one.
  addEventListener('focus', () => m.state && !m.out && asks(m.state).some((a) => a.step === 'ready' && !a.seen) && refresh())
  addEventListener('pageshow', (e) => e.persisted && m.state && again())
  const above = layer(host, shadow)

  const sent = Date.now()
  void gate.state().then(
    (s) => {
      took(s, sent)
      const by = kept.get('live-edit-by')
      if (s.harnesses?.some((h) => h.id === by)) m.by = by!
      if (rec && s.errors) {
        rec.on(hear)
        // What went wrong before this was here to listen.
        for (const e of rec.all()) if (e.kind === 'error' || (e.kind === 'asked' && e.bad)) hear(e)
      }
      applied = runtime.version()
      kept.set('live-edit-left', undefined)
      watchGone()
      const id = Number(kept.get('live-edit-show') ?? NaN)
      kept.set('live-edit-show', undefined)
      const c = find(id)
      m.on = kept.get('live-edit-on') === '1'
      kept.set('live-edit-on', undefined)
      if (!c) return draw()
      m.on = true
      void show(c)
    },
    (e) => (e instanceof Gone ? leave() : (above.stop(), host.remove())),
  )
}
