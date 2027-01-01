// Editing with a keyboard alone, and next to an app that has dialogs of its own.
import type { Page } from '@playwright/test'
import { type Editor, expect, test } from '../helpers.ts'

const heading = (page: Page) => page.getByRole('heading', { level: 1 })
/** Walks with Tab and says whether the focus ever left the toolbar for the app. */
async function leaks(page: Page, steps: number): Promise<string[]> {
  const out: string[] = []
  for (let i = 0; i < steps; i++) {
    await page.keyboard.press('Tab')
    out.push(await page.evaluate(() => document.activeElement?.localName ?? 'nothing'))
  }
  return [...new Set(out)].filter((n) => n !== 'live-edit' && n !== 'body')
}

test('every text can be chosen, changed and looked at with no pointer', async ({ editor: e, page }) => {
  await e.ui.getByRole('button', { name: 'Edit page' }).focus()
  await page.keyboard.press('Enter')
  await expect(e.ui.getByRole('button', { name: /^Changes/ })).toBeFocused()
  const words = e.ui.getByRole('button', { name: 'Words on this page' })
  await words.focus()
  await page.keyboard.press('Enter')
  const list = e.ui.getByRole('dialog', { name: 'Words on this page' })
  await expect(list).toBeVisible()
  await list.getByRole('button', { name: /^Bikes in the workshop, and who/ }).focus()
  await expect(e.ui.locator('.hover')).toBeVisible()
  await page.keyboard.press('Enter')
  await expect(e.pop).toBeVisible()
  await expect(list).toBeHidden()
  await e.words.fill('Who is waiting.')
  await page.keyboard.press('Enter')
  await expect(page.locator('#root').getByText('Who is waiting.')).toBeVisible()
  // Back where the next one can be chosen.
  await expect(words).toBeFocused()
  await e.toast.getByRole('button', { name: 'Before' }).focus()
  await page.keyboard.press('Enter')
  await expect(e.toast.getByRole('button', { name: 'After' })).toBeFocused()
})

test('what has the focus on the page is outlined', async ({ editor: e, page, isMobile }) => {
  await e.on()
  const link = page.getByRole('link', { name: 'Reports' })
  await link.focus()
  await expect(e.ui.locator('.hover')).toBeVisible()
  await page.keyboard.press('Enter')
  await expect(isMobile ? e.pop.getByRole('heading') : e.words).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(e.pop).toHaveCount(0)
  await expect(link).toBeFocused()
})

async function listed(e: Editor, page: Page) {
  await e.on()
  await e.change(heading(page), 'One')
  await e.change(page.getByText('Tell people when'), 'Two')
  await e.open()
}

test('the list keeps the focus, and only a tick box ticks', async ({ editor: e, page, browserName }) => {
  await listed(e, page)
  await expect(e.ui.getByRole('dialog', { name: 'Changes' })).toBeVisible()
  await expect(e.sheet.getByRole('heading', { name: 'Changes' })).toBeFocused()
  // Safari leaves buttons and links out of Tab unless asked.
  if (browserName !== 'webkit') expect(await leaks(page, 25)).toEqual([])
  const one = e.sheet.getByRole('checkbox', { name: 'is now “One”' })
  await one.focus()
  await page.keyboard.press('Space')
  await expect(one).not.toBeChecked()
  await expect(one).toBeFocused()
  await e.sheet.getByRole('button', { name: /^“Todays jobs” is now “One”/ }).click()
  await expect(e.sheet).toBeHidden()
  await expect(e.ui.locator('.hover')).toBeVisible()
  await e.toast.getByRole('button', { name: 'Before' }).click()
  await expect(heading(page)).toHaveText('Todays jobs')
  await e.toast.getByRole('button', { name: 'After' }).click()
  await expect(heading(page)).toHaveText('One')
  await e.toast.getByRole('button', { name: 'Back to the list' }).click()
  await expect(one).not.toBeChecked()

  await e.sheet.getByRole('button', { name: 'Undo: “Todays jobs” is now “One”' }).click()
  await expect(heading(page)).toHaveText('Todays jobs')
  await expect(e.sheet.getByRole('checkbox', { name: 'is now “Two”' })).toBeFocused()
  await e.sheet.getByRole('checkbox').uncheck()
  await expect(e.sheet.getByRole('link', { name: /^Send/ })).toHaveCount(0)
  await e.sheet.getByRole('button', { name: 'Send', exact: true }).click()
  await expect(e.sheet.getByRole('alert')).toContainText('Tick at least one')
})

test('a row on another page goes there without losing the toolbar', async ({ editor: e, page }) => {
  await listed(e, page)
  await e.shut()
  await e.off()
  await page.getByRole('link', { name: 'Reports' }).click()
  await expect(heading(page)).toHaveText('Reports')
  await e.on()
  await e.open()
  await expect(e.sheet).toContainText('Home page')
  await e.sheet.getByRole('button', { name: /^“Todays jobs” is now “One”/ }).click()
  await expect(heading(page)).toHaveText('One')
  await expect(e.ui.locator('.hover')).toBeVisible()
  await expect(e.toast.getByRole('button', { name: 'Back to the list' })).toBeVisible()
})

test('looking again while a request runs leaves the focus and the scroll alone', async ({ editor: e, page }) => {
  await listed(e, page)
  await e.shut()
  await e.ui.getByRole('button', { name: 'Ask', exact: true }).click()
  await e.pop.getByLabel('What would you like?').fill('take your time')
  await e.pop.getByRole('button', { name: 'Ask', exact: true }).click()
  await e.open()
  await expect(e.sheet).toContainText('Working on it')
  const undo = e.sheet.getByRole('button', { name: 'Undo: “Todays jobs”' })
  await undo.focus()
  const was = await undo.elementHandle()
  await page.waitForResponse((r) => r.url().includes('api/state?watch'))
  await page.waitForTimeout(300)
  await expect(undo).toBeFocused()
  expect(await was!.evaluate((b) => b.isConnected)).toBe(true)
})

test('an app’s own focus trap doesn’t take the focus from the toolbar', async ({ editor: e, page, isMobile }) => {
  // Written as Radix's dialogs do it.
  await page.evaluate(() => {
    const box = document.querySelector('main section, main > div:last-child, main')!
    const own = box.querySelector<HTMLElement>('button')!
    let last = own
    document.addEventListener('focusin', (x) => (box.contains(x.target as Node) ? (last = x.target as HTMLElement) : last.focus()))
    document.addEventListener('focusout', (x) => x.relatedTarget && !box.contains(x.relatedTarget as Node) && last.focus())
    own.focus()
  })
  await e.on()
  await e.tap(page.getByRole('heading', { name: 'Ready for colection' }))
  await expect(isMobile ? e.pop.getByRole('heading') : e.words).toBeFocused()
  await e.words.click()
  await expect(e.words).toBeFocused()
  await e.words.fill('')
  await page.keyboard.type('Ready')
  await expect(e.words).toHaveValue('Ready')
})

test('a native dialog of the app’s doesn’t switch the toolbar off', async ({ editor: e, page }) => {
  await e.on()
  await page.evaluate(() => {
    const d = document.createElement('dialog')
    d.id = 'theirs'
    d.innerHTML = '<p>Are you sure?</p><button>Yes</button>'
    document.body.append(d)
    d.showModal()
  })
  const theirs = page.locator('#theirs')
  await expect(theirs).toBeVisible()
  await e.open()
  // Escape is for the list first, and for their dialog once nothing of ours is open.
  await page.keyboard.press('Escape')
  await expect(e.sheet).toBeHidden()
  await expect(theirs).toBeVisible()
  // Taken away with the toolbar in it, as a framework does.
  await theirs.evaluate((d) => d.remove())
  await expect(e.ui.getByRole('button', { name: /^Changes/ })).toBeVisible()
  await e.change(heading(page), 'Still works')
  await expect(heading(page)).toHaveText('Still works')
})
