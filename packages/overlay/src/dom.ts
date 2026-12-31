type Child = Node | string | false | null | undefined
type Props<T> = Partial<Omit<T, 'style' | 'children'>> & { class?: string; on?: Partial<{ [K in keyof HTMLElementEventMap]: (e: HTMLElementEventMap[K]) => void }>; data?: Record<string, string> }

/** Builds elements directly, so nothing a person or a page wrote is ever read as markup. */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, props: Props<HTMLElementTagNameMap[K]> = {}, ...children: Child[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag)
  const { class: cls, on, data, ...rest } = props
  if (cls) el.className = cls
  for (const [k, v] of Object.entries(rest)) {
    if (k.startsWith('aria')) (el as unknown as Record<string, unknown>)[k] = v
    else if (v !== undefined) (el as unknown as Record<string, unknown>)[k] = v
  }
  for (const [k, v] of Object.entries(data ?? {})) el.dataset[k] = v
  for (const [k, f] of Object.entries(on ?? {})) el.addEventListener(k, f as EventListener)
  el.append(...children.filter((c): c is Node | string => c !== false && c != null))
  return el
}

const ICONS = {
  pen: 'M4 20h4L19 9l-4-4L4 16zM13 7l4 4',
  x: 'M6 6l12 12M18 6L6 18',
  undo: 'M9 7L4 12l5 5M4 12h10a6 6 0 016 6v1',
  eye: 'M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12zM12 9a3 3 0 100 6 3 3 0 000-6',
  browse: 'M5 4l14 6-6 2-2 6z',
  ok: 'M5 12l5 5 9-10',
  spark: 'M12 4l1.8 6.2L20 12l-6.2 1.8L12 20l-1.8-6.2L4 12l6.2-1.8z',
}
export function icon(name: keyof typeof ICONS): SVGSVGElement {
  const ns = 'http://www.w3.org/2000/svg'
  const svg = document.createElementNS(ns, 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('aria-hidden', 'true')
  const path = document.createElementNS(ns, 'path')
  path.setAttribute('d', ICONS[name])
  svg.append(path)
  return svg
}
