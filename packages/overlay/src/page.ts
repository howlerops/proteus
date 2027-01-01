// What can be read off the app's page, and what to call it.
import type { Change, TextState } from './types.ts'

/** What a person would call it. */
const NAMES: Record<string, string> = {
  h1: 'Page title', h2: 'Heading', h3: 'Heading', h4: 'Heading', h5: 'Heading', h6: 'Heading', button: 'Button', a: 'Link', label: 'Label',
  th: 'Column name', td: 'Table cell', input: 'Field', textarea: 'Field', select: 'Field', img: 'Picture', li: 'List item',
}
export const nameOf = (el: Element): string => NAMES[el.localName] ?? 'Text'

/** Where words sit that aren't simply on the page, and what to call them there. */
const PLACES = { 'aria-label': 'Read aloud, not shown', alt: 'Picture description', placeholder: 'Hint in the empty field', title: 'Shown when a mouse rests on it' } as const
type Attribute = keyof typeof PLACES
const tidy = (s: string | null) => (s ?? '').replace(/\s+/g, ' ').trim()
const own = (el: Element) => [...el.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => tidy(n.textContent))

export const words = (el: Element): string[] =>
  [...new Set([...own(el), ...(['placeholder', 'alt', 'aria-label', 'title'] as const).map((a) => tidy(el.getAttribute(a)))].filter(Boolean))]

export interface Kind {
  name: string
  /** Seen on the page, and not only read aloud or shown in some moments. */
  shown: boolean
  aloud: boolean
}
export function kind(el: Element, text: string): Kind {
  const shown = own(el).includes(text)
  const at = (Object.keys(PLACES) as Attribute[]).filter((a) => tidy(el.getAttribute(a)) === text)
  return { name: shown || !at.length ? 'Words on the page' : PLACES[at[0]!], shown: shown || !at.length, aloud: at.includes('aria-label') }
}

/** Why words can't be changed here. */
export function why(el: Element, t: TextState): string {
  if (t.state === 'data') return 'This comes from your records, so it changes there.'
  if (t.state === 'code') return 'This is in the code, but not where I can change it. A developer can.'
  const k = kind(el, t.text)
  if (k.shown && k.aloud) return 'These words are here twice: once to see and once to be read aloud. A developer can change both together.'
  return 'More than one place could set these words. A developer can change them.'
}

/** The link to another page of this site that something is, or is in. Taps don't follow links while editing. */
export function linkOf(el: Element): HTMLAnchorElement | undefined {
  const a = el.closest<HTMLAnchorElement>('a[href]')
  if (!a || a.matches('[download]') || a.protocol !== location.protocol || a.origin !== location.origin || a.pathname.startsWith('/__live/')) return
  // A link that leads to where they are is a button that only looks like one.
  return a.pathname + a.search === location.pathname + location.search ? undefined : a
}

/** A page's address, in words, as the gate's Send page has it. One that holds no words is shown as it is. */
export function pageName(route: string): string {
  const parts = route.split('/').filter(Boolean)
  if (!parts.length) return 'Home page'
  // A number or an id says nothing. What it's under does.
  const last = parts.findLast((p) => /^[\p{L}_-]*\p{L}[\p{L}_-]*$/u.test(p))?.replace(/[-_]/g, ' ')
  return last ? `${last[0]!.toUpperCase()}${last.slice(1)} page` : route
}

export function say(c: Change): string {
  if (!c.look) return `“${c.from}” is now “${c.to}”`
  const what = c.label ? `${c.look} of “${c.label}”` : c.look
  return c.to === 'None' ? `${what} is taken off` : `${what} is now ${c.to}`
}

/** How an element looks, all of it, to tell whether a style made any difference. */
export function looksLike(el: Element): string {
  const s = getComputedStyle(el)
  return [...s].map((p) => s.getPropertyValue(p)).join(';')
}

interface Rect { left: number; top: number; right: number; bottom: number }
export interface Spot { left: number; top: number; height: number }
const GAP = 12
/** Where the box goes: beside what is being changed wherever there's room, and never over all of it. */
export function spot(r: Rect, w: number, tall: number, view: { width: number; height: number }, bar = 80): Spot {
  const [low, high] = [view.height - bar, GAP]
  const left = Math.max(GAP, Math.min(r.left, view.width - w - GAP))
  // What has scrolled out of sight takes up no room.
  const [top, bottom] = [Math.min(r.top, low), Math.max(r.bottom, 0)]
  const below = { left, top: bottom + GAP, height: low - bottom - GAP }
  const above = { left, top: 0, height: top - GAP - high }
  const side = (x: number) => ({ left: x, top: Math.max(high, Math.min(r.top, low - Math.min(tall, low - high))), height: low - high })
  const sides = [r.right + GAP, r.left - GAP - w].filter((x) => x >= GAP && x + w <= view.width - GAP).map(side)
  const fits = [below, above, ...sides].find((s) => s.height >= tall)
  // Not all of it fits anywhere, so it scrolls where there's the most room.
  const best = fits ?? [below, above, ...sides].reduce((a, b) => (b.height > a.height ? b : a))
  // What is being changed fills the screen.
  if (!fits && best.height < 140) return { left, top: Math.max(high, low - tall), height: Math.min(tall, low - high) }
  const height = Math.min(tall, best.height)
  return { left: best.left, top: best === above ? top - GAP - height : best.top, height }
}

/** Matches the page behind it, however the app switches themes. */
export function dark(): boolean {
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
