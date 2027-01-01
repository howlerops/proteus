import { route } from './dom.ts'

const KEYS = ['keydown', 'keyup', 'keypress', 'beforeinput', 'input', 'compositionstart', 'compositionend', 'paste', 'copy', 'cut']
const PRESSES = ['pointerdown', 'pointerup', 'pointercancel', 'mousedown', 'mouseup', 'click', 'dblclick', 'auxclick', 'contextmenu']
const MOVES = ['touchstart', 'touchmove', 'touchend', 'wheel']

/**
 * Keeps the toolbar usable whatever the app has open. It sits above everything, the app never hears what
 * happens inside it, and a dialog of the app's that switches off the rest of the page takes it along.
 */
export function layer(host: HTMLElement, shadow: ShadowRoot): { stop(): void } {
  const inside = (e: Event) => e.composedPath().includes(host)
  const ours = (e: Event) => {
    if (!inside(e)) return
    route(e)
    // Here, at the very start of its way, because a dialog's focus trap listens further in.
    e.stopImmediatePropagation()
  }
  for (const t of [...KEYS, ...PRESSES]) addEventListener(t, ours, true)
  for (const t of MOVES) addEventListener(t, ours, { capture: true, passive: true })
  /** What had the focus in here, until it goes to the page. */
  let last: HTMLElement | null = null
  shadow.addEventListener('focusin', (e) => (last = e.composedPath()[0] as HTMLElement), true)
  addEventListener('pointerdown', (e) => inside(e) || (last = null), true)
  for (const t of ['focusin', 'focusout'])
    addEventListener(t, (e) => {
      if (t === 'focusin') last = inside(e) ? (e.composedPath()[0] as HTMLElement) : null
      if (inside(e)) ours(e)
      // A trap would take the focus straight back.
      else if ((e as FocusEvent).relatedTarget === host) e.stopImmediatePropagation()
    }, true)
  // These stay inside by themselves.
  for (const t of ['change', 'cancel', 'close', 'toggle', 'focusin']) shadow.addEventListener(t, route, true)

  const modals: Element[] = [...document.querySelectorAll('dialog')].filter((d) => d.matches(':modal'))
  let stopped = false
  const lift = () => {
    if (stopped) return
    const to = modals.findLast((d) => d.isConnected && d.matches(':modal')) ?? document.documentElement
    // Gone with the app's dialog, if the toolbar was in it.
    const had = (shadow.activeElement as HTMLElement | null) ?? (host.isConnected ? null : last)
    const list = shadow.querySelector<HTMLDialogElement>('dialog[open]')
    if (host.parentNode !== to) to.append(host)
    removed.disconnect()
    // The app may take its dialog off the page with the toolbar in it.
    if (to !== document.documentElement) removed.observe(document.documentElement, { childList: true, subtree: true })
    try {
      // Whatever was shown last is on top.
      if (host.matches(':popover-open')) host.hidePopover()
      host.showPopover()
    } catch {
      // An older browser. It still shows, under the app's own dialogs.
    }
    if (list) {
      list.close()
      list.showModal()
    }
    if (had && shadow.activeElement !== had) had.focus({ preventScroll: true })
  }
  const removed = new MutationObserver(() => {
    if (!host.isConnected || (host.parentNode !== document.documentElement && !(host.parentNode as Element).matches(':modal'))) lift()
  })
  const opened = new MutationObserver((all) => {
    for (const { target } of all) {
      const at = modals.indexOf(target as Element)
      if (at >= 0) modals.splice(at, 1)
      if ((target as Element).matches('dialog:modal')) modals.push(target as Element)
      else if (at < 0) continue
      lift()
    }
  })
  opened.observe(document.documentElement, { subtree: true, attributeFilter: ['open'] })
  // A menu or a message of the app's that shows itself above everything.
  const above = (e: Event) => e.target !== host && (e as ToggleEvent).newState === 'open' && (e.target as Element).matches?.('[popover]') && lift()
  document.addEventListener('toggle', above, true)
  host.popover = 'manual'
  lift()
  return {
    stop() {
      stopped = true
      removed.disconnect()
      opened.disconnect()
      document.removeEventListener('toggle', above, true)
    },
  }
}
