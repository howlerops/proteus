// Typed words are never lost, and nobody is left guessing what became of a change.
import { expect, test } from '../helpers.ts'

const heading = (page: import('@playwright/test').Page) => page.getByRole('heading', { level: 1 })

test('words stay when the network is gone, a style is picked, or another place is tapped', async ({ editor: e, page, context }) => {
  await e.on()
  await e.tap(heading(page))
  await e.words.fill('Half a sentence')
  await context.setOffline(true)
  await e.pop.getByRole('button', { name: 'Change', exact: true }).click()
  await expect(e.pop.getByRole('alert')).toContainText('offline')
  await expect(e.words).toHaveValue('Half a sentence')
  await expect(e.words).toBeFocused()
  await context.setOffline(false)

  await e.pop.getByText('Style', { exact: true }).click()
  await e.pop.getByRole('group', { name: 'Text size' }).getByRole('button', { name: 'Large', exact: true }).click()
  await expect(heading(page)).toHaveCSS('font-size', '18px')
  await expect(e.words).toHaveValue('Half a sentence')

  // Somewhere the box doesn't cover.
  await page.locator('nav strong').click()
  await expect(e.pop.getByRole('alert')).toContainText('You haven’t pressed Change yet')
  await expect(e.words).toHaveValue('Half a sentence')
  await e.words.press('Escape')
  await expect(e.words).toHaveValue('Half a sentence')
  await e.words.press('Enter')
  await expect(heading(page)).toHaveText('Half a sentence')
  e.attacked = true
})

test('a style that does nothing here is taken back, and said', async ({ editor: e, page }) => {
  // The app's own rule wins, as a stricter one somewhere in a real app would.
  await page.evaluate(() => {
    const s = new CSSStyleSheet()
    s.replaceSync('h1 { font-size: 30px !important; line-height: 36px !important }')
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, s]
  })
  await e.on()
  await e.tap(heading(page))
  await e.pop.getByText('Style', { exact: true }).click()
  await e.pop.getByRole('group', { name: 'Text size' }).getByRole('button', { name: 'Large', exact: true }).click()
  await expect(e.pop.getByRole('alert')).toContainText('makes no difference here, so nothing changed')
  await expect(heading(page)).toHaveClass('text-3xl font-bold')
  await e.pop.getByRole('button', { name: 'Close' }).click()
  await e.open()
  await expect(e.sheet).toContainText('Nothing yet.')
})

test('a sent change can be taken back, and the page shows the site’s own words again', async ({ editor: e, page, w }) => {
  await e.on()
  await e.change(heading(page), "Today's jobz")
  await e.open()
  const tab = await e.send()
  await expect(tab.getByRole('heading', { name: 'Sent' })).toBeVisible()
  await tab.close()
  const pulls = w.pulls.length
  await page.reload()
  await expect(heading(page)).toHaveText("Today's jobz")
  await e.on()
  await e.open()
  await expect(e.sheet).toContainText('Sent today')
  await e.sheet.getByRole('button', { name: 'Take back' }).click()
  await expect(e.sheet.getByRole('alert')).toContainText('The developer can still see it')
  await expect(e.sheet).not.toContainText('Waiting for a developer')
  await expect(heading(page)).toHaveText('Todays jobs')
  expect(w.pulls.length).toBe(pulls)
  // And it can be changed again.
  await e.shut()
  await e.change(heading(page), "Today's jobs")
  await expect(heading(page)).toHaveText("Today's jobs")
})
