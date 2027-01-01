// What a person would notice at a glance: nothing cut off, nothing on top of something else,
// buttons big enough for a thumb, words dark enough to read. In light and in dark.
import type { Page } from '@playwright/test'
import { type Editor, expect, test } from '../helpers.ts'

/** Problems with everything visible inside the toolbar, or on the whole page. */
async function problems(page: Page, inside: 'live-edit' | 'body', thumb: boolean): Promise<string[]> {
  return page.evaluate(
    ([inside, thumb]) => {
      const out: string[] = []
      const root = inside === 'body' ? document.body : document.querySelector('live-edit')!.shadowRoot!.querySelector('.root')!
      const px = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!
      const rgba = (c: string) => {
        px.clearRect(0, 0, 1, 1)
        px.fillStyle = c
        px.fillRect(0, 0, 1, 1)
        return [...px.getImageData(0, 0, 1, 1).data] as [number, number, number, number]
      }
      const light = ([r, g, b]: number[]) => {
        const f = (v: number) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
        return 0.2126 * f(r!) + 0.7152 * f(g!) + 0.0722 * f(b!)
      }
      const behind = (el: Element) => {
        for (let e: Element | null = el; e; e = e.parentElement) {
          const c = rgba(getComputedStyle(e).backgroundColor)
          if (c[3] > 250) return c
        }
        return rgba(getComputedStyle(document.documentElement).colorScheme.startsWith('dark') ? 'black' : 'white')
      }
      const name = (el: Element) => `${el.localName}.${el.className} "${(el.getAttribute('aria-label') ?? el.textContent ?? '').trim().slice(0, 30)}"`
      const shown = [...root.querySelectorAll<HTMLElement>('*')].filter((e) => !e.closest('.sr') && e.checkVisibility({ visibilityProperty: true }) && e.getBoundingClientRect().width > 0)
      // What scrolled out of a list is fine.
      const inView = (r: DOMRect, el: Element) => {
        for (let e = el.parentElement; e && e !== root; e = e.parentElement) {
          if (!/auto|scroll/.test(getComputedStyle(e).overflowY)) continue
          const b = e.getBoundingClientRect()
          if (r.bottom <= b.top || r.top >= b.bottom) return false
        }
        return true
      }
      /** The part of it that a list hasn't scrolled out of sight. */
      const seen = (el: Element) => {
        let { left, right, top, bottom } = el.getBoundingClientRect()
        for (let e = el.parentElement; e && e !== root; e = e.parentElement) {
          if (!/auto|scroll/.test(getComputedStyle(e).overflowY)) continue
          const b = e.getBoundingClientRect()
          top = Math.max(top, b.top)
          bottom = Math.min(bottom, b.bottom)
        }
        return { left, right, top, bottom }
      }
      if (inside === 'body' && document.documentElement.scrollWidth > innerWidth) out.push(`the page scrolls sideways by ${document.documentElement.scrollWidth - innerWidth}`)
      const controls: HTMLElement[] = []
      for (const el of shown) {
        const r = el.getBoundingClientRect()
        const s = getComputedStyle(el)
        if (!inView(r, el)) continue
        const own = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent!.trim())
        if (el.matches('button, a, textarea, .button')) controls.push(el)
        if (r.left < -0.5 || r.right > innerWidth + 0.5) out.push(`${name(el)} is off the side: ${r.left} to ${r.right}`)
        if (inside !== 'body' && getComputedStyle(el).position === 'fixed' && !el.matches('.box') && (r.top < -0.5 || r.bottom > innerHeight + 0.5)) out.push(`${name(el)} is off the screen: ${r.top} to ${r.bottom} of ${innerHeight}`)
        // A long sentence in the toast ends in dots on purpose.
        const dots = s.webkitLineClamp !== 'none'
        if (own && !dots && s.display !== 'inline' && (el.scrollWidth > el.clientWidth + 1 || (s.overflowY !== 'visible' && el.scrollHeight > el.clientHeight + 1))) out.push(`${name(el)} is cut off`)
        if (el.matches('button, .button') && r.height < (thumb ? 43.5 : 31.5)) out.push(`${name(el)} is only ${r.height} tall`)
        if (el.matches('.tick:has(input)') && Math.min(r.height, r.width) < (thumb ? 43.5 : 31.5)) out.push(`${name(el)} is hard to hit`)
        if (inside !== 'body' && el.matches('textarea, .data')) {
          const [a, b] = [light(rgba(s.borderTopColor)), light(behind(el.parentElement!))]
          const ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)
          if (ratio < 3) out.push(`the edge of ${name(el)} is hard to see: ${ratio.toFixed(1)}`)
        }
        if (thumb && el.matches('textarea, input:not([type=checkbox])') && parseFloat(s.fontSize) < 16) out.push(`${name(el)} would make an iPhone zoom in`)
        if (own && !el.closest(':disabled, [aria-disabled=true]')) {
          const [a, b] = [light(rgba(s.color)), light(behind(el))]
          const ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)
          if (ratio < 4.5) out.push(`${name(el)} is hard to read: ${ratio.toFixed(1)}`)
        }
      }
      for (const [i, a] of controls.entries())
        for (const b of controls.slice(i + 1)) {
          if (a.contains(b) || b.contains(a)) continue
          const [x, y] = [seen(a), seen(b)]
          const over = x.left < y.right - 1 && y.left < x.right - 1 && x.top < y.bottom - 1 && y.top < x.bottom - 1
          // A sheet with a shade behind it is meant to cover the toolbar.
          const layer = (e: Element) => e.closest('.sheet, .pop, .bar, .toast, .card')
          if (over && layer(a) === layer(b)) out.push(`${name(a)} overlaps ${name(b)}`)
        }
      // Whatever can be pressed has to be on top at the middle of what shows of it.
      const from = inside === 'body' ? document : document.querySelector('live-edit')!.shadowRoot!
      const open = root.querySelector('.sheet[open]')
      for (const el of controls) {
        if (open && !open.contains(el)) continue
        const r = seen(el)
        const [x, y] = [(r.left + r.right) / 2, (r.top + r.bottom) / 2]
        if (y < 0 || y > innerHeight || getComputedStyle(el).pointerEvents === 'none') continue
        const top = from.elementFromPoint(x, y)
        if (top && !el.contains(top) && !top.contains(el)) out.push(`${name(el)} is under ${name(top)}`)
      }
      return out
    },
    [inside, thumb] as const,
  )
}

async function look(e: Editor, name: string, thumb: boolean, page = e.page, inside: 'live-edit' | 'body' = 'live-edit') {
  for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme })
    // The editor's own setting, whatever the sample app looks like.
    await page.evaluate((d) => document.querySelector('live-edit')?.toggleAttribute('data-dark', d), colorScheme === 'dark')
    expect.soft(await problems(page, inside, thumb), `${name}, ${colorScheme}`).toEqual([])
  }
}

test('every part of the editor fits and reads well', async ({ editor: e, page, browserName, isMobile: thumb }) => {
  test.setTimeout(90_000)
  await look(e, 'closed', thumb)
  await e.on()
  await look(e, 'on', thumb)
  await e.tap(page.locator('p[data-le]').first())
  await look(e, 'words', thumb)
  await e.pop.getByText('Style').click()
  // Beside what is being changed, and never on top of it.
  const [over, under] = [(await e.pop.boundingBox())!, (await page.locator('p[data-le]').first().boundingBox())!]
  expect(over.x < under.x + under.width && under.x < over.x + over.width && over.y < under.y + under.height && under.y < over.y + over.height, JSON.stringify({ over, under })).toBe(false)
  await look(e, 'style', thumb)
  await e.shot('style')
  await e.words.fill('A much longer line than there was before, long enough to wrap several times on a phone and at least twice on a computer.')
  await look(e, 'long words', thumb)
  await e.pop.getByRole('button', { name: 'Close' }).click()
  await expect(e.pop).toContainText('You haven’t pressed Change yet')
  await look(e, 'leaving with words', thumb)
  await e.shot('unsaved')
  await e.pop.getByRole('button', { name: 'Change', exact: true }).click()
  await expect(e.pop).toBeHidden()
  await look(e, 'just changed', thumb)
  await e.shot('changed')
  await e.ui.getByRole('button', { name: 'Words on this page' }).click()
  await look(e, 'words on the page', thumb)
  await e.shot('words')
  await e.shut()
  // On a phone it would widen the app's own page, and the browser would zoom out.
  await e.ui.getByRole('button', { name: 'Ask', exact: true }).click()
  await look(e, 'asking', thumb)
  await e.pop.getByLabel('What would you like?').fill('show how late')
  await e.pop.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(e.toast).toContainText('Ready to look at', { timeout: 30_000 })
  await look(e, 'ready', thumb)
  await e.change(page.getByRole('heading', { level: 1 }), thumb ? 'Averyverylongword' : 'Averyveryverylongwordthatnobodywouldeverputinaheadingbutsomebodywill')
  await e.open()
  await look(e, 'list', thumb)
  await e.shot('list')
  if (browserName === 'chromium') {
    await e.tryIt(async (tab) => void (await expect(tab.locator('iframe')).toBeVisible()))
    await expect(e.sheet).not.toContainText('Try it first')
    await look(e, 'looked at', thumb)
    await e.shot('looked-at')
    await e.sheet.getByRole('button', { name: 'Nearly, but…' }).click()
    await look(e, 'replying', thumb)
    await e.pop.getByRole('button', { name: 'Close' }).click()
    await e.open()
  }
  // Gone to one of them.
  await e.sheet.getByRole('button', { name: /^“Todays jobs” is now/ }).click()
  await expect(e.toast.getByRole('button', { name: 'Back to the list' })).toBeFocused()
  await look(e, 'one change', thumb)
  await e.shot('one-change')
  await e.toast.getByRole('button', { name: 'Back to the list' }).click()
  await e.sheet.getByRole('button', { name: 'Remove' }).click()
  await look(e, 'removed', thumb)
  await e.sheet.getByRole('button', { name: 'Put it back' }).click()
  const [tab] = await Promise.all([page.context().waitForEvent('page'), e.sheet.getByRole('link', { name: /^Send/ }).click()])
  await expect(tab.getByRole('button', { name: 'Send' })).toBeVisible()
  await look(e, 'send page', thumb, tab, 'body')
  await tab.screenshot({ path: `shots/${e.project}-send.png` })
  await tab.getByRole('button', { name: 'Send' }).click()
  await expect(tab.getByRole('heading', { name: 'Sent' })).toBeVisible()
  await look(e, 'sent page', thumb, tab, 'body')
  await tab.close()
  await page.reload()
  await e.on()
  await e.open()
  await expect(e.sheet).toContainText('Waiting for a developer')
  await look(e, 'waiting', thumb)
  await e.shot('waiting')
})

test('the list can be used zoomed in four times', async ({ editor: e, page }) => {
  await e.on()
  await e.change(page.getByRole('heading', { level: 1 }), 'First')
  await e.change(page.getByText('Tell people when'), 'Second')
  await page.setViewportSize({ width: 320, height: 256 })
  await e.open()
  await look(e, 'small list', true)
  const undo = e.sheet.getByRole('button', { name: 'Undo' }).last()
  const send = e.sheet.getByRole('link', { name: 'Send 2' })
  for (const b of [undo, send]) {
    await b.scrollIntoViewIfNeeded()
    await expect(b).toBeInViewport({ ratio: 1 })
  }
  await undo.click()
  await expect(e.sheet.getByRole('link', { name: 'Send 1' })).toBeVisible()
  await e.shut()
  await e.tap(page.getByRole('heading', { level: 1 }))
  await look(e, 'small box', true)
})
