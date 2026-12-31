import { h } from './dom.ts'
import type { Inspect } from './types.ts'

const KEY = 'live-edit-tally'

/** Local mode's counts: how many labels were found, and how long changes took. Numbers only, never words. */
export class Tally {
  #n = { found: 0, data: 0, missed: 0, times: [] as number[] }
  constructor() {
    try {
      this.#n = { ...this.#n, ...(JSON.parse(sessionStorage.getItem(KEY) ?? '{}') as object) }
    } catch {}
  }
  #save() {
    try {
      sessionStorage.setItem(KEY, JSON.stringify(this.#n))
    } catch {}
  }
  tapped(texts: Inspect['texts']) {
    if (!texts.length) return
    if (texts.some((t) => t.state === 'words')) this.#n.found++
    else if (texts.some((t) => t.state === 'unsure')) this.#n.missed++
    else this.#n.data++
    this.#save()
  }
  /** The last tap said "records", and the person says it was a label. */
  missed() {
    this.#n.data = Math.max(0, this.#n.data - 1)
    this.#n.missed++
    this.#save()
  }
  changed(ms: number) {
    this.#n.times.push(Math.round(ms))
    this.#save()
  }
  text(): string {
    const t = [...this.#n.times].sort((a, b) => a - b)
    const labels = this.#n.found + this.#n.missed
    return `labels found: ${this.#n.found} of ${labels}\nfrom records: ${this.#n.data}\nchanges: ${t.length}\nmiddle time: ${t[Math.floor(t.length / 2)] ?? 0} ms\nslowest time: ${t.at(-1) ?? 0} ms`
  }
  view(button: (label: string, act: () => void, cls?: string) => HTMLElement): HTMLElement {
    const text = h('p', { class: 'hint' }, this.text().replaceAll('\n', ' · '))
    const copy = button('Copy results', () => void navigator.clipboard.writeText(this.text()).then(() => (copy.textContent = 'Copied')), 'sm outline')
    return h('div', {}, h('p', { class: 'group' }, 'Your test so far'), text, h('div', { class: 'row' }, copy))
  }
}
