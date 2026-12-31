import { h, icon } from './dom.ts'
import { Gone } from './http.ts'
import { css } from './style.ts'
import { Tally } from './tally.ts'
import type { Ask, Change, Edit, Inspect, Runtime, State, Transport } from './types.ts'

/** What a person would call it. */
const NAMES: Record<string, string> = {
  h1: 'Page title', h2: 'Heading', h3: 'Heading', h4: 'Heading', h5: 'Heading', h6: 'Heading', button: 'Button', a: 'Link', label: 'Label',
  th: 'Column name', td: 'Table cell', input: 'Field', textarea: 'Field', select: 'Field', img: 'Picture', li: 'List item',
}
const WORD_ATTRIBUTES = ['placeholder', 'alt', 'aria-label', 'title'] as const

interface Picked {
  el: HTMLElement
  marks: string[]
  info: Inspect
}

export function start(runtime: Runtime, gate: Transport): void {
  const host = document.createElement('live-edit')
  const shadow = host.attachShadow({ mode: 'open' })
  const sheetCss = new CSSStyleSheet()
  sheetCss.replaceSync(css)
  shadow.adoptedStyleSheets = [sheetCss]
  const root = h('div', { class: 'root' })
  shadow.append(root)
  // Outside the app's own tree, so a redraw can't remove it and a dialog there can't switch it off.
  document.documentElement.append(host)

  let state: State
  let on = false
  let open = false
  let busy = false
  let picked: Picked | undefined
  /** Writing a request: about what was tapped, or about the page. */
  let asking: { marks: string[]; about: string } | undefined
  let draft = ''
  let hover: Element | undefined
  let last: number | undefined
  let without: number | undefined
  let note: string | undefined
  let applied = -1
  const skip = new Set<number>()
  const tally = new Tally()

  const hoverBox = h('div', { class: 'box hover', hidden: true })
  const selBox = h('div', { class: 'box sel', hidden: true })
  const bar = h('div', { class: 'float bar', role: 'toolbar', ariaLabel: 'Page editor' })
  const toast = h('div', { class: 'float toast', role: 'status', hidden: true })
  const pop = h('div', { class: 'float pop', role: 'dialog', ariaLabel: 'Edit', hidden: true })
  const shade = h('div', { class: 'shade', hidden: true, on: { click: () => shut() } })
  const sheet = h('section', { class: 'sheet', role: 'dialog', ariaLabel: 'Changes', hidden: true })
  root.append(hoverBox, selBox, bar, toast, pop, shade, sheet)
  // The app shouldn't react to taps and keys meant for the toolbar.
  for (const t of ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'click', 'keydown', 'keyup', 'focusin', 'input', 'touchstart', 'touchend', 'wheel']) host.addEventListener(t, (e) => e.stopPropagation())

  const phone = () => innerWidth <= 600
  const waiting = () => state.changes.filter((c) => !c.sent)
  const asks = () => (state.asks ?? []).filter((a) => !a.sent)
  const kept = () => asks().filter((a) => a.step === 'kept')
  const find = (id?: number) => state.changes.find((c) => c.id === id)
  const say = (c: Change) => (c.look ? `${c.look}: ${c.from} is now ${c.to}` : `“${c.from}” is now “${c.to}”`)
  /** Back to the page everyone gets. Once only: a cache that ignores the rules could send this one again. */
  const leave = () => {
    host.remove()
    on = false
    try {
      if (sessionStorage.getItem('live-edit-left')) return
      sessionStorage.setItem('live-edit-left', '1')
    } catch {
      return
    }
    location.reload()
  }
  const failed = (e: unknown) => (e instanceof Gone && leave(), e instanceof Error && e.name === 'Error' && e.message ? e.message : 'Something went wrong, and nothing changed.')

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
  const words = (el: HTMLElement): string[] => {
    const out = [...el.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent!.replace(/\s+/g, ' ').trim())
    for (const a of WORD_ATTRIBUTES) out.push(el.getAttribute(a)?.trim() ?? '')
    return [...new Set(out.filter(Boolean))]
  }

  const pick = async (el: HTMLElement) => {
    if (busy) return
    const marks = runtime.trace(el)
    hover = undefined
    try {
      const info = await gate.inspect(marks, words(el))
      picked = { el, marks, info }
      asking = undefined
      note = undefined
      tally.tapped(info.texts)
      if (phone()) el.scrollIntoView({ block: 'center' })
    } catch (e) {
      picked = undefined
      note = failed(e)
    }
    draw()
    if (!phone()) (pop.querySelector('textarea') ?? pop.querySelector('button'))?.focus({ preventScroll: true })
  }
  const block = (e: Event) => {
    if (!on || mine(e)) return
    e.preventDefault()
    e.stopImmediatePropagation()
  }
  for (const t of ['mousedown', 'mouseup', 'dblclick', 'auxclick', 'submit', 'dragstart']) addEventListener(t, block, true)
  // Left to scroll and pinch as usual: only the app is kept from seeing them.
  for (const t of ['pointerdown', 'touchstart', 'touchend']) addEventListener(t, (e) => on && !mine(e) && e.stopImmediatePropagation(), { capture: true, passive: true })
  addEventListener('click', (e) => {
    if (!on || mine(e)) return
    block(e)
    const el = target(e)
    if (el) void pick(el)
    else close()
  }, true)
  // A switched-off button gets no click, but its label can still need fixing.
  addEventListener('pointerup', (e) => {
    if (!on || mine(e)) return
    const el = target(e)
    if (el?.matches(':disabled')) void pick(el)
    e.stopImmediatePropagation()
  }, true)
  addEventListener('pointermove', (e) => {
    const el = on && !picked && !asking && e.pointerType !== 'touch' && !mine(e) ? target(e) : undefined
    if (el !== hover) {
      hover = el
      place()
    }
  }, { capture: true, passive: true })
  addEventListener('keydown', (e) => {
    if (!on && !open) return
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopImmediatePropagation()
      if (open) shut()
      else if (picked || asking) close()
      else stop()
    }
  }, true)

  // ---- doing things ----

  const work = async (f: () => Promise<void>) => {
    if (busy) return
    busy = true
    note = undefined
    draw()
    try {
      await f()
    } catch (e) {
      note = failed(e)
    }
    busy = false
    draw()
  }
  const patch = async () => {
    await gate.patch(without)
    applied = state.version
  }
  /** Did the page really change the way it was asked to? */
  const shows = async (p: Picked, test: (el: Element) => boolean): Promise<boolean> => {
    for (const wait of [0, 30, 100, 400]) {
      await new Promise((ok) => setTimeout(ok, wait))
      const all = p.marks[0] ? document.querySelectorAll(`[data-le="${CSS.escape(p.marks[0])}"]`) : []
      if ((p.el.isConnected && test(p.el)) || [...all].some(test)) return true
    }
    return false
  }

  const save = (edits: { edit: Edit; test: (el: Element) => boolean }[], keepOpen: boolean) =>
    work(async () => {
      const p = picked!
      without = undefined
      for (const { edit, test } of edits) {
        const began = performance.now()
        const done = await gate.change(edit, location.pathname, state.version)
        state = done.state
        await patch()
        const c = find(done.id ?? undefined)
        last = c?.id
        if (c?.cold) continue
        if (await shows(p, test)) tally.changed(performance.now() - began)
        else {
          if (c) {
            state = await gate.undo(c.id)
            await patch()
          }
          last = undefined
          throw new Error("That isn't what sets this text, so I put it back. A developer can change it.")
        }
      }
      if (keepOpen) picked = { ...p, info: await gate.inspect(p.marks, words(p.el)) }
      else picked = undefined
    })
  const undo = (id: number) =>
    work(async () => {
      if (without === id) without = undefined
      state = await gate.undo(id)
      if (last === id) last = undefined
      await patch()
    })
  const keep = (id: number) =>
    work(async () => {
      state = await gate.keep(id)
      await patch()
    })
  const peek = (id: number) =>
    work(async () => {
      without = without === id ? undefined : id
      await gate.patch(without)
    })
  /** Marks of what is on screen now, in order. The gate looks up what the source says there. */
  const seen = () =>
    [...document.querySelectorAll<HTMLElement>('[data-le]')]
      .filter((el) => {
        const r = el.getBoundingClientRect()
        return r.width > 0 && r.bottom > 0 && r.top < innerHeight && (words(el).length || el.matches('input, select, textarea, img'))
      })
      .slice(0, 400)
      .map((el) => el.dataset.le!)
  const request = (text: string) =>
    work(async () => {
      state = await gate.ask!(text, location.pathname, asking!.marks, seen())
      asking = undefined
      picked = undefined
      draft = ''
      last = undefined
      watch()
    })
  const settle = (id: number, how: 'accept' | 'drop') =>
    work(async () => {
      state = await gate[how]!(id)
    })
  let timer: ReturnType<typeof setTimeout> | undefined
  /** Looks again every so often while a request is being worked on. */
  const watch = () => {
    clearTimeout(timer)
    if (asks().some((a) => a.step === 'working')) timer = setTimeout(() => void refresh().then(watch), document.hidden ? 15_000 : 1500)
  }
  const close = () => {
    picked = undefined
    asking = undefined
    note = undefined
    draw()
  }
  const shut = () => {
    open = false
    const back = without !== undefined
    without = undefined
    if (back) void work(patch)
    else draw()
  }
  const stop = () => {
    on = false
    picked = undefined
    asking = undefined
    hover = undefined
    if (without !== undefined) {
      without = undefined
      void work(patch)
    } else draw()
  }

  // ---- drawing ----

  const button = (label: string | Node, act: () => void, cls = '', name?: string) => h('button', { type: 'button', class: cls, disabled: busy, ...(name ? { ariaLabel: name, title: name } : {}), on: { click: act } }, label)

  function drawBar() {
    const n = waiting().length + kept().length
    const count = h('span', { class: 'count' }, String(n))
    if (!on) {
      const b = button(icon('pen'), () => ((on = true), draw()))
      b.append('Edit page')
      if (n) b.append(count)
      return bar.replaceChildren(b)
    }
    const changes = button('Changes ', () => ((open = true), (picked = asking = undefined), draw()))
    changes.append(count)
    const ask = state.ask && button('Ask', () => ((asking = { marks: [], about: 'this page' }), (picked = undefined), (note = undefined), draw(), focusPop()))
    bar.replaceChildren(changes, ...(ask ? [h('i'), ask] : []), h('i'), button(icon('x'), stop, 'icon', 'Stop editing'))
  }

  /** The last ten minutes. A press on the gate's page starts it again, with this page left as it is. */
  const ending = () => state.left !== undefined && !!state.home && state.left < 600
  let soon: ReturnType<typeof setTimeout> | undefined
  function drawToast() {
    const c = find(last)
    const news = asks().find((a) => a.step === 'ready') ?? asks().find((a) => a.step === 'working')
    toast.hidden = open || !!picked || !!asking || !(note || ending() || (on && (c || news || !waiting().length)))
    if (toast.hidden) return
    if (note) toast.replaceChildren(h('span', { class: 'err' }, note), button(icon('x'), () => ((note = undefined), draw()), 'sm icon quiet', 'Dismiss'))
    else if (ending()) toast.replaceChildren(h('span', {}, 'Editing stops in a few minutes.'), h('a', { class: 'button sm quiet', href: state.home!, target: '_blank', rel: 'noopener' }, 'Keep going'))
    else if (c) toast.replaceChildren(h('span', {}, c.cold ? `${say(c)}. You'll see it once it's live.` : say(c)), ...(c.cold ? [] : [button(without === c.id ? 'After' : 'Before', () => peek(c.id), 'sm quiet')]), button('Undo', () => undo(c.id), 'sm quiet'))
    else if (news) toast.replaceChildren(h('span', {}, news.step === 'ready' ? `Ready to look at: ${news.text}` : `Working on it: ${news.text}`), ...(news.step === 'ready' ? [button('See it', () => ((open = true), draw()), 'sm quiet')] : []))
    else toast.replaceChildren(h('span', {}, 'Tap anything to change it'))
  }

  function drawPop() {
    pop.hidden = (!picked && !asking) || open
    root.classList.toggle('popped', !pop.hidden)
    if (pop.hidden) return
    if (asking) return drawAsk(asking)
    const { el, marks, info } = picked!
    const name = NAMES[el.localName] ?? 'Text'
    const top = h('div', { class: 'top' }, h('h3', {}, name), button(icon('x'), close, 'icon sm quiet', 'Close'))
    const fields: { area: HTMLTextAreaElement; text: Extract<Inspect['texts'][number], { state: 'words' }> }[] = []
    const body: Node[] = []
    for (const t of info.texts) {
      if (t.state === 'words') {
        const area = h('textarea', { value: t.text, rows: 1, ariaLabel: 'Words', disabled: busy, on: { input: () => fit(area), keydown: (e) => e.key === 'Enter' && !e.isComposing && (e.preventDefault(), submit()) } })
        fields.push({ area, text: t })
        body.push(h('label', {}, area))
      } else if (info.texts.length > 1) body.push(h('div', { class: 'data' }, t.text))
    }
    const submit = () => {
      const edits = fields
        .filter((f) => f.area.value.trim() && f.area.value.trim() !== f.text.text)
        .map(({ area, text }) => {
          const to = area.value.replace(/\s+/g, ' ').trim()
          return { edit: { kind: 'words', at: text.at, from: text.text, to } as Edit, test: (x: Element) => words(x as HTMLElement).includes(to) }
        })
      if (edits.length) void save(edits, false)
      else fields[0]?.area.focus()
    }
    if (!fields.length) {
      const unsure = info.texts.some((t) => t.state === 'unsure')
      const line = !info.texts.length ? 'There are no words of its own here.' : unsure ? 'More than one place could set these words, so a developer needs to change them.' : 'This comes from your records. Change it in the app itself.'
      body.push(h('p', {}, line))
      if (state.local && info.texts.length) body.push(button('No, it’s a label', () => (tally.missed(), close()), 'sm outline'))
    }
    const shared = info.texts.some((t) => t.state === 'words' && t.shared)
    const here = marks[0] ? document.querySelectorAll(`[data-le="${CSS.escape(marks[0])}"]`).length : 0
    if (shared) body.push(h('p', { class: 'hint' }, 'Other places use this too, so it changes there as well.'))
    if (note) body.push(h('p', { class: 'err' }, note))
    if (fields.length) body.push(h('div', { class: 'row end' }, button(busy ? 'Changing…' : 'Change', submit, 'primary sm')))
    if (info.lookAt && info.looks.length) body.push(looks(info, here))
    if (state.ask) body.push(h('div', { class: 'row more' }, button('Ask for something else', () => ((asking = { marks, about: `this ${name.toLowerCase()}` }), (note = undefined), draw(), focusPop()), 'outline sm')))
    const wasOpen = pop.querySelector('details')?.open
    pop.replaceChildren(top, ...body)
    const d = pop.querySelector('details')
    if (d && (wasOpen || !fields.length)) d.open = true
    for (const f of fields) fit(f.area)
  }
  const focusPop = () => pop.querySelector('textarea')?.focus({ preventScroll: true })
  function drawAsk({ about }: { about: string }) {
    const area = h('textarea', { value: draft, rows: 3, ariaLabel: 'What would you like?', placeholder: 'Show how long each bike has been waiting', disabled: busy, on: { input: () => ((draft = area.value), fit(area)) } })
    const go = () => (draft.trim() ? void request(draft) : area.focus())
    pop.replaceChildren(
      h('div', { class: 'top' }, h('h3', {}, `Change ${about}`), button(icon('x'), close, 'icon sm quiet', 'Close')),
      h('label', {}, area),
      h('p', { class: 'hint' }, 'An AI makes the change in a copy, and you see it before anything is kept. It gets your words and the code, not what the page shows.'),
      ...(note ? [h('p', { class: 'err' }, note)] : []),
      h('div', { class: 'row end' }, button(busy ? 'Asking…' : 'Ask', go, 'primary sm')),
    )
    fit(area)
  }
  const fit = (a: HTMLTextAreaElement) => {
    a.style.height = 'auto'
    a.style.height = `${a.scrollHeight + 2}px`
  }

  function looks(info: Inspect, here: number) {
    const sets = info.looks.map((l) => {
      const all = state.looks.find((x) => x.name === l.name)?.options ?? []
      return h('fieldset', {}, h('legend', {}, l.name), h('div', { class: 'opts' }, ...all.map((o) => {
        const now = l.now === o.class
        const b = button(o.name, () => void save([{ edit: { kind: 'look', at: info.lookAt!, look: l.name, from: null, to: now ? null : o.class }, test: (x) => x.classList.contains(o.class) !== now }], true))
        b.ariaPressed = String(now)
        return b
      })))
    })
    const where = info.shared ? 'This look is shared with other places, so it changes there as well.' : here > 1 ? `Changes all ${here} of these on this page.` : undefined
    return h('details', {}, h('summary', {}, 'Style'), where && h('p', { class: 'hint' }, where), ...sets)
  }

  function drawSheet() {
    sheet.hidden = shade.hidden = !open
    if (!open) return
    const all = waiting()
    const ids = [...all.filter((c) => c.clash === null), ...kept()].filter((c) => !skip.has(c.id)).map((c) => c.id)
    const row = (c: Change) => {
      const box = h('input', { type: 'checkbox', id: `c${c.id}`, checked: ids.includes(c.id), disabled: c.clash !== null, on: { change: () => (skip.has(c.id) ? skip.delete(c.id) : skip.add(c.id), draw()) } })
      const meta = c.clash !== null
        ? [h('span', { class: 'hint err' }, c.clash ? `Someone else changed this to “${c.clash}”` : 'This part of the page has changed'), ...(c.clash ? [button('Keep mine', () => keep(c.id), 'outline sm')] : [])]
        : [h('span', { class: 'hint' }, without === c.id ? 'Showing the page before this change' : c.cold ? 'You’ll see it once it’s live' : c.shared ? 'Other places use this too' : c.route)]
      return h('div', { class: 'item' }, box, h('label', { htmlFor: `c${c.id}` }, say(c)),
        h('div', { class: 'acts' }, c.clash === null && !c.cold && button(icon('eye'), () => peek(c.id), 'icon sm quiet', without === c.id ? 'Show after' : 'Show before'), button(icon('undo'), () => undo(c.id), 'icon sm quiet', 'Undo')),
        h('div', { class: 'meta' }, ...meta))
    }
    const asked = (a: Ask) => {
      const try_ = h('a', { class: 'button outline sm', href: gate.look!(a.id), target: '_blank', rel: 'noopener' }, 'Try it')
      const box = a.step === 'kept' ? h('input', { type: 'checkbox', id: `c${a.id}`, checked: ids.includes(a.id), on: { change: () => (skip.has(a.id) ? skip.delete(a.id) : skip.add(a.id), draw()) } }) : icon('spark')
      const meta = {
        working: () => [h('span', { class: 'hint' }, 'Working on it. You can carry on.')],
        ready: () => [a.note && h('p', { class: 'hint' }, a.note), try_, button('Keep it', () => settle(a.id, 'accept'), 'primary sm')],
        kept: () => [h('span', { class: 'hint' }, 'You’ll see it here once it’s live'), try_],
        failed: () => [h('p', { class: 'hint err' }, a.note)],
      }[a.step]()
      return h('div', { class: 'item' }, box, h('label', { htmlFor: `c${a.id}` }, a.text), h('div', { class: 'acts' }, button(icon(a.step === 'working' ? 'x' : 'undo'), () => settle(a.id, 'drop'), 'icon sm quiet', a.step === 'working' ? 'Stop' : 'Remove')), h('div', { class: 'meta' }, ...meta))
    }
    const sent = state.sends.filter((s) => !s.live)
    const body = h('div', { class: 'body' },
      ...asks().map(asked),
      ...(all.length || asks().length ? all.map(row) : [h('p', { class: 'empty' }, 'Nothing yet. Changes you make are kept here until you send them.')]),
      ...(sent.length ? [h('p', { class: 'group' }, 'With a developer'), ...sent.map((s) => h('div', { class: 'item' }, icon('ok'), s.url ? h('a', { class: 'quiet', href: s.url, target: '_blank', rel: 'noopener' }, `${s.count} sent`) : h('span', {}, `${s.count} sent`)))] : []),
      state.local && tally.view(button))
    if (note) body.prepend(h('p', { class: 'err' }, note))
    const label = `Send ${ids.length || ''}`.trim()
    const send = gate.send
      ? button(label, () => gate.send!(ids), 'primary')
      : state.send
        ? h('a', { class: 'button primary', href: `${state.send}?pick=${ids.join(',')}`, target: '_blank', rel: 'noopener', ariaDisabled: String(!ids.length || busy) }, label)
        : undefined
    sheet.replaceChildren(
      h('header', {}, h('h3', {}, 'Changes'), button(icon('x'), shut, 'icon quiet', 'Close')),
      body,
      ...((all.length || kept().length) && send ? [h('footer', {}, h('p', { class: 'hint' }, ids.length ? 'A developer checks these before they go live.' : 'Pick at least one.'), send)] : []),
    )
  }

  function place() {
    for (const [box, el] of [[hoverBox, hover], [selBox, picked?.el]] as const) {
      const r = el?.isConnected && !open ? el.getBoundingClientRect() : undefined
      box.hidden = !r
      if (r) Object.assign(box.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px` })
    }
    if (pop.hidden) return
    if (phone()) {
      // Sit on top of the on-screen keyboard.
      const v = visualViewport
      pop.style.setProperty('--kb', `${v ? Math.max(0, innerHeight - v.height - v.offsetTop) : 0}px`)
      return
    }
    const tall = pop.offsetHeight
    if (!picked) {
      pop.style.left = `${Math.max(12, innerWidth / 2 - 160)}px`
      pop.style.top = `${innerHeight - tall - 80}px`
      return
    }
    const r = picked.el.getBoundingClientRect()
    let y = r.bottom + 12
    if (y + tall > innerHeight - 80) y = Math.max(12, r.top - tall - 12)
    pop.style.left = `${Math.max(12, Math.min(r.left, innerWidth - 332))}px`
    pop.style.top = `${y}px`
  }

  function draw() {
    host.toggleAttribute('data-dark', dark())
    drawBar()
    drawSheet()
    drawPop()
    drawToast()
    place()
  }

  addEventListener('scroll', place, { capture: true, passive: true })
  addEventListener('resize', place)
  visualViewport?.addEventListener('resize', place)
  const remind = () => {
    clearTimeout(soon)
    if (state.left && state.left >= 600) soon = setTimeout(() => void refresh(), (state.left - 595) * 1000)
  }
  // Sent, undone or answered in another window.
  const refresh = async () => {
    if (busy) return
    const next = await gate.state().catch((e) => void (e instanceof Gone && leave()))
    if (!next) return
    state = next
    remind()
    if (applied !== state.version && without === undefined) await patch().catch(() => {})
    // Redrawing a box someone is typing in would take the words and the keyboard away.
    if (picked || asking) drawBar(), drawToast(), place()
    else draw()
  }
  document.addEventListener('visibilitychange', () => document.visibilityState === 'visible' && void refresh())
  addEventListener('pageshow', (e) => e.persisted && void refresh())

  void gate.state().then(
    (s) => {
      state = s
      applied = runtime.version()
      try {
        sessionStorage.removeItem('live-edit-left')
      } catch {}
      draw()
      void gate.gone?.().then(leave)
      watch()
      remind()
    },
    (e) => (e instanceof Gone ? leave() : host.remove()),
  )
}

/** Matches the page behind it, however the app switches themes. */
function dark(): boolean {
  for (const el of [document.body, document.documentElement]) {
    const c = getComputedStyle(el).backgroundColor
    const px = document.createElement('canvas').getContext?.('2d', { willReadFrequently: true })
    if (!px || !c) break
    px.fillStyle = c
    px.fillRect(0, 0, 1, 1)
    const [r = 0, g = 0, b = 0, a = 0] = px.getImageData(0, 0, 1, 1).data
    if (a > 128) return r * 0.3 + g * 0.6 + b * 0.1 < 110
  }
  return getComputedStyle(document.documentElement).colorScheme.includes('dark') && matchMedia('(prefers-color-scheme: dark)').matches
}
