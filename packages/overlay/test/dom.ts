// A stand-in for the browser, with only what the toolbar uses and no layout: elements, focus, native dialogs
// and events on their way through a shadow root. It keeps these tests fast. Real browsers run the ones in e2e.
type Any = any

interface Listener { type: string; act: (e: Any) => void; capture: boolean; once: boolean }
class Target {
  listeners: Listener[] = []
  addEventListener(type: string, act: Any, options?: Any) {
    this.listeners.push({ type, act, capture: options === true || !!options?.capture, once: !!options?.once })
  }
  removeEventListener(type: string, act: Any) {
    this.listeners = this.listeners.filter((l) => l.type !== type || l.act !== act)
  }
  dispatchEvent(e: Ev) {
    return send(this, e)
  }
}

export class Ev {
  type: string
  bubbles = true
  composed = true
  defaultPrevented = false
  stopped = false
  target: Any
  path: Any[] = []
  constructor(type: string, init: object = {}) {
    this.type = type
    Object.assign(this, init)
  }
  composedPath() {
    return this.path
  }
  preventDefault() {
    this.defaultPrevented = true
  }
  stopPropagation() {
    this.stopped = true
  }
  stopImmediatePropagation() {
    this.stopped = true
  }
}

function send(at: Any, e: Ev): boolean {
  const path: Any[] = []
  for (let n = at; n; n = n.parentNode ?? (e.composed ? n.host : undefined)) path.push(n)
  if (path.at(-1) === document) path.push(win)
  e.path = path
  e.target = at
  const run = (n: Any, capture: boolean) => {
    for (const l of [...n.listeners] as Listener[]) {
      if (e.stopped || l.type !== e.type || l.capture !== capture) continue
      if (l.once) n.listeners = n.listeners.filter((x: Listener) => x !== l)
      l.act(e)
    }
  }
  for (const n of [...path].reverse()) run(n, true)
  for (const n of e.bubbles ? path : [at]) run(n, false)
  return !e.defaultPrevented
}

class FakeNode extends Target {
  static TEXT_NODE = 3
  nodeType = 1
  parentNode: Any = null
  childNodes: Any[] = []
  get parentElement() {
    return this.parentNode instanceof FakeElement ? this.parentNode : null
  }
  get firstChild() {
    return this.childNodes[0] ?? null
  }
  get nextSibling() {
    const all = this.parentNode?.childNodes ?? []
    return all[all.indexOf(this) + 1] ?? null
  }
  get isConnected(): boolean {
    for (let n: Any = this; n; n = n.parentNode ?? n.host) if (n === document) return true
    return false
  }
  getRootNode() {
    let n: Any = this
    while (n.parentNode) n = n.parentNode
    return n
  }
  insertBefore(n: Any, at: Any) {
    n.remove()
    const i = at ? this.childNodes.indexOf(at) : this.childNodes.length
    this.childNodes.splice(i, 0, n)
    n.parentNode = this
  }
  append(...all: Any[]) {
    for (const n of all) this.insertBefore(typeof n === 'string' ? new Text(n) : n, null)
  }
  replaceChildren(...all: Any[]) {
    for (const n of [...this.childNodes]) n.remove()
    this.append(...all)
  }
  remove() {
    const from = this.parentNode
    if (!from) return
    const was = this.isConnected
    // The focus is lost with the element that had it.
    for (let a = active(); a; a = a.parentNode ?? a.host) if (a === this) forget()
    from.childNodes.splice(from.childNodes.indexOf(this), 1)
    this.parentNode = null
    for (const m of [...modals]) if (!m.isConnected) modals.splice(modals.indexOf(m), 1), (m.modal = false)
    if (was) noticed(from, 'childList')
  }
  get textContent(): string {
    return this.childNodes.map((n) => n.textContent).join('')
  }
  set textContent(t: string) {
    this.replaceChildren(t)
  }
}
class Text extends FakeNode {
  data: string
  constructor(data: string) {
    super()
    this.data = data
    this.nodeType = 3
  }
  get textContent() {
    return this.data
  }
  set textContent(t: string) {
    this.data = t
  }
}

const FOCUS = ['a', 'button', 'input', 'textarea', 'select', 'summary']
const REFLECT = ['id', 'href', 'role', 'popover', 'type']
export class FakeElement extends FakeNode {
  localName: string
  attributes = new Map<string, string>()
  dataset: Record<string, string> = {}
  style: Any = {}
  /** What the browser would work out for it. */
  computed: Record<string, string> = {}
  className = ''
  hidden = false
  rect = { left: 10, top: 10, right: 210, bottom: 40, width: 200, height: 30 }
  offsetWidth = 320
  offsetHeight = 240
  scrollHeight = 30
  scrollTop = 0
  scrolled = 0
  #tab: number | undefined
  shadowRoot: Any
  modal = false
  shown = false
  value = ''
  constructor(name: string) {
    super()
    this.localName = name
    for (const k of REFLECT) Object.defineProperty(this, k, { get: () => this.getAttribute(k) ?? '', set: (v) => this.setAttribute(k, v), configurable: true })
  }
  get tabIndex() {
    return this.#tab ?? (FOCUS.includes(this.localName) ? 0 : -1)
  }
  set tabIndex(n: number) {
    this.#tab = n
  }
  get open() {
    return this.attributes.has('open')
  }
  set open(v: boolean) {
    if (v === this.open) return
    if (v) this.setAttribute('open', '')
    else this.removeAttribute('open')
  }
  get classList() {
    const list = () => this.className.split(' ').filter(Boolean)
    return {
      contains: (c: string) => list().includes(c),
      toggle: (c: string, on: boolean) => void (this.className = [...list().filter((x) => x !== c), ...(on ? [c] : [])].join(' ')),
    }
  }
  attachShadow() {
    this.shadowRoot = new Shadow(this)
    return this.shadowRoot
  }
  getAttribute(k: string) {
    return this.attributes.get(k) ?? null
  }
  setAttribute(k: string, v: string) {
    this.attributes.set(k, String(v))
    noticed(this, k)
  }
  removeAttribute(k: string) {
    this.attributes.delete(k)
    noticed(this, k)
  }
  toggleAttribute(k: string, on: boolean) {
    if (on) this.attributes.set(k, '')
    else this.attributes.delete(k)
  }
  getBoundingClientRect() {
    return this.rect
  }
  scrollIntoView() {
    this.scrolled++
  }
  scrollBy() {}
  get inert(): boolean {
    // A native dialog switches off everything outside it, things shown above it too.
    const top = modals.at(-1)
    if (!top) return false
    for (let n: Any = this; n; n = n.parentNode ?? n.host) if (n === top) return false
    return true
  }
  focus() {
    const from = active()
    if (!this.isConnected || this.inert || (this.#tab === undefined && this.tabIndex < 0) || from === this) return
    for (let n: Any = this; n; n = n.parentNode ?? n.host) if (n.hidden || (n.localName === 'dialog' && !n.open)) return
    forget()
    focused = this
    const seen = (el: Any, other: Any) => (el?.getRootNode().host && el.getRootNode() !== other?.getRootNode() ? el.getRootNode().host : el)
    if (from) send(from, new Ev('focusout', { relatedTarget: seen(this, from), composed: from.getRootNode() !== this.getRootNode() }))
    if (focused === this) send(this, new Ev('focusin', { relatedTarget: seen(from, this), composed: from?.getRootNode() !== this.getRootNode() }))
  }
  click() {
    if (this.inert) return
    send(this, new Ev('pointerdown', { pointerType: 'mouse' }))
    send(this, new Ev('click', { clientX: 1, clientY: 1 }))
  }
  showModal() {
    if (this.open) throw new Error('already open')
    this.modal = true
    modals.push(this)
    this.open = true
    ;(this.querySelector('button') as Any)?.focus()
  }
  close() {
    modals.splice(modals.indexOf(this), 1)
    this.modal = false
    this.open = false
    if (active() && this.contains(active())) forget()
  }
  showPopover() {
    if (!this.isConnected) throw new Error('not on the page')
    this.shown = true
  }
  hidePopover() {
    this.shown = false
  }
  contains(el: Any) {
    for (let n = el; n; n = n.parentNode ?? n.host) if (n === this) return true
    return false
  }
  closest(s: string) {
    for (let n: Any = this; n instanceof FakeElement; n = n.parentNode) if (n.matches(s)) return n
    return null
  }
  matches(s: string): boolean {
    return s.split(',').some((one) => {
      const parts = one.trim().split(/\s+(?![^[]*\])/)
      if (!fits(this, parts.pop()!)) return false
      let n: Any = this.parentNode
      for (const p of parts.reverse()) {
        while (n instanceof FakeElement && !fits(n, p)) n = n.parentNode
        if (!(n instanceof FakeElement)) return false
        n = n.parentNode
      }
      return true
    })
  }
  querySelectorAll(s: string) {
    return all(this).filter((e) => e.matches(s))
  }
  querySelector(s: string) {
    return this.querySelectorAll(s)[0] ?? null
  }
}
class Shadow extends FakeNode {
  host: Any
  adoptedStyleSheets: Any[] = []
  constructor(host: Any) {
    super()
    this.host = host
  }
  get activeElement() {
    return focused?.getRootNode() === this ? focused : null
  }
  querySelectorAll(s: string) {
    return all(this).filter((e) => e.matches(s))
  }
  querySelector(s: string) {
    return this.querySelectorAll(s)[0] ?? null
  }
}
const all = (n: Any): FakeElement[] => n.childNodes.flatMap((k: Any) => (k instanceof FakeElement ? [k, ...all(k)] : []))
function fits(el: Any, s: string): boolean {
  for (const [, tag, id, cls, attr, op, , value, pseudo] of s.matchAll(/^([\w*-]+)|#([\w-]+)|\.([\w-]+)|\[([\w-]+)(?:(\^?=)("?)([^\]"]*)\6)?\]|:([\w-]+)/g)) {
    if (tag && tag !== '*' && el.localName !== tag) return false
    if (id && el.getAttribute('id') !== id) return false
    if (cls && !el.className.split(' ').includes(cls)) return false
    if (attr) {
      const has = attr === 'data-le' ? el.dataset.le : el.getAttribute(attr)
      if (has == null || (op === '=' && has !== value) || (op === '^=' && !has.startsWith(value))) return false
    }
    if (pseudo === 'modal' && !el.modal) return false
    if (pseudo === 'popover-open' && !el.shown) return false
    if (pseudo === 'disabled' && !el.disabled) return false
  }
  return true
}

let focused: Any
const modals: Any[] = []
/** The element that really has the focus, inside the toolbar too. */
export const active = (): Any => focused
const forget = () => void (focused = undefined)
const observers: { act: (r: Any[], o: Any) => void; on: Any[] }[] = []
function noticed(target: Any, what: string) {
  // What happens inside a shadow root can't be watched from outside.
  if (target.getRootNode() !== document) return
  for (const o of observers) {
    for (const { options } of o.on) if (what === 'childList' ? options.childList : options.attributeFilter?.includes(what)) queueMicrotask(() => o.on.length && o.act([{ target }], o))
  }
}

export const document: Any = new FakeNode()
export const win: Any = new Target()
document.documentElement = new FakeElement('html')
document.append(document.documentElement)
document.body = new FakeElement('body')
document.head = new FakeElement('head')
document.documentElement.append(document.head, document.body)
Object.assign(document, {
  visibilityState: 'visible', hidden: false,
  createElement: (t: string) => new FakeElement(t),
  createElementNS: (_: string, t: string) => new FakeElement(t),
  createTextNode: (t: string) => new Text(t),
  querySelectorAll: (s: string) => document.documentElement.querySelectorAll(s),
  querySelector: (s: string) => document.documentElement.querySelector(s),
})
Object.defineProperty(document, 'activeElement', {
  get: () => {
    const host = focused?.getRootNode().host
    return focused ? (host ?? focused) : document.body
  },
})
/** What became of the page. */
export const page = { reloads: 0, pushed: [] as string[] }
const store = new Map<string, string>()
export const location: Any = { pathname: '/', search: '', origin: 'http://app', assign: (to: string) => page.pushed.push(`load ${to}`), reload: () => void page.reloads++ }
Object.defineProperty(globalThis, 'navigator', { value: { userAgent: 'Mozilla/5.0 Chrome/150.0.0.0 Safari/537.36' }, configurable: true, writable: true })
Object.assign(globalThis, {
  document, location, innerWidth: 1280, innerHeight: 720, visualViewport: null,
  Node: FakeNode, Element: FakeElement, HTMLElement: FakeElement, PopStateEvent: Ev,
  addEventListener: win.addEventListener.bind(win),
  dispatchEvent: win.dispatchEvent.bind(win),
  history: { pushState: (_: Any, __: string, to: string) => (page.pushed.push(to), (location.pathname = to)) },
  sessionStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k) },
  CSSStyleSheet: class { replaceSync() {} },
  CSS: { escape: (s: string) => s },
  matchMedia: () => ({ matches: false }),
  getComputedStyle: (el: Any) => Object.assign(Object.keys(el.computed), { getPropertyValue: (k: string) => el.computed[k], backgroundColor: '', colorScheme: '' }),
  MutationObserver: class {
    o = { act: undefined as Any, on: [] as Any[] }
    constructor(act: Any) {
      this.o.act = act
      observers.push(this.o)
    }
    observe(target: Any, options: Any) {
      this.o.on.push({ target, options })
    }
    disconnect() {
      this.o.on = []
    }
  },
})

/** A new page, with nothing left of the last one. */
export function reset(): void {
  win.listeners = []
  document.listeners = []
  observers.length = 0
  modals.length = 0
  store.clear()
  forget()
  document.body.replaceChildren()
  for (const n of document.documentElement.childNodes.slice(2)) n.remove()
  Object.assign(page, { reloads: 0, pushed: [] })
  Object.assign(globalThis, { innerWidth: 1280, innerHeight: 720, visualViewport: null })
  location.pathname = '/'
}
