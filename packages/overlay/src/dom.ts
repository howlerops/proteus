type Act<T> = (el: T, e: Event) => void
export type Child = Kid | false | '' | undefined
export type Kid = V | string
type Props<K extends keyof HTMLElementTagNameMap> = Partial<Omit<HTMLElementTagNameMap[K], 'style' | 'children'>> & {
  class?: string
  /** Keeps its element from one drawing to the next, and with it the focus. */
  key?: string | number
  role?: string
  on?: Record<string, Act<HTMLElementTagNameMap[K]>>
} & { [aria: `aria-${string}`]: string | undefined }

/** What an element should be like. Drawing again changes only what is different. */
export interface V {
  tag: string
  key: string | number | undefined
  props: Record<string, unknown>
  on: Record<string, Act<never>>
  kids: Kid[]
}

const real = (kids: Child[]) => kids.filter((c): c is Kid => !!c)
export const h = <K extends keyof HTMLElementTagNameMap>(tag: K, { key, on, ...props }: Props<K> = {} as Props<K>, ...kids: Child[]): V => ({ tag, key, props, on: on ?? {}, kids: real(kids) })

const ICONS = {
  pen: 'M4 20h4L19 9l-4-4L4 16zM13 7l4 4',
  x: 'M6 6l12 12M18 6L6 18',
  ok: 'M5 12l5 5 9-10',
  spark: 'M12 4l1.8 6.2L20 12l-6.2 1.8L12 20l-1.8-6.2L4 12l6.2-1.8z',
}
export const icon = (name: keyof typeof ICONS): V => ({ tag: 'svg', key: undefined, props: { icon: name }, on: {}, kids: [] })

/** What each element was last drawn as. */
const was = new WeakMap<Node, V>()

function svg(name: keyof typeof ICONS): SVGSVGElement {
  const ns = 'http://www.w3.org/2000/svg'
  const el = document.createElementNS(ns, 'svg')
  el.setAttribute('viewBox', '0 0 24 24')
  el.setAttribute('aria-hidden', 'true')
  const path = document.createElementNS(ns, 'path')
  path.setAttribute('d', ICONS[name])
  el.append(path)
  return el
}

/** Nothing a person or a page wrote is ever read as markup: it only goes into text and properties. */
function set(el: Element, k: string, v: unknown, before: unknown) {
  const it = el as unknown as Record<string, unknown>
  if (k === 'role' || k.startsWith('aria-')) {
    if (v === undefined) el.removeAttribute(k)
    else if (v !== before) el.setAttribute(k, String(v))
  } else if (k === 'class') {
    if (v !== before) el.className = String(v ?? '')
  } else if (v === undefined) {
    if (typeof before === 'boolean') it[k] = false
    else el.removeAttribute(k)
  } else if (v !== before || ((k === 'value' || k === 'checked') && it[k] !== v)) it[k] = v
}
function dress(el: Element, v: V) {
  const old = was.get(el)
  if (v.tag !== 'svg') {
    for (const k of Object.keys(old?.props ?? {})) if (!(k in v.props)) set(el, k, undefined, old!.props[k])
    for (const [k, x] of Object.entries(v.props)) if (old || x !== undefined) set(el, k, x, old?.props[k])
    render(el, v.kids)
  }
  was.set(el, v)
  return el
}
const make = (v: V) => dress(v.tag === 'svg' ? svg(v.props.icon as keyof typeof ICONS) : document.createElement(v.tag), v)
const alike = (a: V | undefined, b: V) => a?.tag === b.tag && a.key === b.key && a.props.icon === b.props.icon

/** Makes an element hold these, and keeps every element that is still wanted. */
export function render(into: Element | ShadowRoot, kids: Kid[]): void {
  const wanted = new Set(kids.map((k) => (typeof k === 'string' ? undefined : k.key)).filter((k) => k !== undefined))
  const kept = new Map<string | number, Element>()
  for (const n of [...into.childNodes]) {
    const key = was.get(n)?.key
    if (key === undefined) continue
    if (wanted.has(key)) kept.set(key, n as Element)
    else n.remove()
  }
  let at: ChildNode | null = into.firstChild
  for (const k of kids) {
    let n: ChildNode
    if (typeof k === 'string') {
      if (at?.nodeType === Node.TEXT_NODE) {
        n = at
        if (n.textContent !== k) n.textContent = k
      } else n = document.createTextNode(k)
    } else {
      const old: ChildNode | null | undefined = k.key === undefined ? at : kept.get(k.key)
      n = old && alike(was.get(old), k) ? dress(old as Element, k) : make(k)
    }
    if (n === at) at = at.nextSibling
    else into.insertBefore(n, at)
  }
  while (at) {
    const next: ChildNode | null = at.nextSibling
    at.remove()
    at = next
  }
}

/** Hands an event to whoever asked for it, from the innermost out. */
export function route(e: Event): void {
  for (const n of e.composedPath()) {
    const act = was.get(n as Node)?.on[e.type] as Act<unknown> | undefined
    act?.(n, e)
  }
}
