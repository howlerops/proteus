import { expect, test } from '../helpers.ts'

const heading = (page: import('@playwright/test').Page) => page.getByRole('heading', { level: 1 })

test('fixes a typo on the live page, and it stays', async ({ editor: e, page }) => {
  await page.getByRole('button', { name: 'Submit' }).click()
  await page.getByPlaceholder('Anything they should know').fill('Bring the old chain')

  await e.shot('1-page')
  await e.on()
  await e.tap(heading(page))
  await e.shot('2-tapped')
  await e.words.fill("Today's jobs")
  await e.pop.getByRole('button', { name: 'Change', exact: true }).click()
  await expect(heading(page)).toHaveText("Today's jobs")
  await expect(e.toast).toContainText('Changed. Only you can see it until you send it.')
  await e.shot('3-changed')

  // Open panels and typed text are still there.
  await expect(page.getByPlaceholder('Anything they should know')).toHaveValue('Bring the old chain')
  // Also after changing a list that several parts draw from.
  await e.change(page.getByRole('link', { name: 'Custmers' }), 'Customers')
  await expect(page.getByRole('link', { name: 'Customers', exact: true })).toBeVisible()
  await expect(page.getByPlaceholder('Anything they should know')).toHaveValue('Bring the old chain')

  // A redraw keeps it.
  await e.off()
  await page.getByRole('button', { name: 'Close' }).click()
  await expect(page.getByPlaceholder('Anything they should know')).toBeHidden()
  await expect(heading(page)).toHaveText("Today's jobs")

  // Going to another page and back keeps it.
  await page.getByRole('link', { name: 'Reports' }).click()
  await expect(heading(page)).toHaveText('Reports')
  await page.getByRole('link', { name: 'Jobs' }).click()
  await expect(heading(page)).toHaveText("Today's jobs")

  // A reload keeps it, and the old words never flash by.
  await page.addInitScript(() => {
    const seen: string[] = ((window as unknown as { seen: string[] }).seen = [])
    new MutationObserver(() => {
      const t = document.querySelector('h1')?.textContent
      if (t && t !== seen.at(-1)) seen.push(t)
    }).observe(document, { childList: true, subtree: true, characterData: true })
  })
  await page.reload()
  await expect(heading(page)).toHaveText("Today's jobs")
  expect(await page.evaluate(() => (window as unknown as { seen: string[] }).seen)).toEqual(["Today's jobs"])
})

test('nobody else sees it', async ({ editor: e, page, browser, w }) => {
  await e.on()
  await e.change(heading(page), 'Only for me')
  await expect(heading(page)).toHaveText('Only for me')
  const other = await browser.newContext()
  const p = await other.newPage()
  await p.goto(w.app)
  await expect(heading(p)).toHaveText('Todays jobs')
  await expect(p.locator('live-edit')).toHaveCount(0)
  await other.close()
})

test('finds words wherever they were written', async ({ editor: e, page }) => {
  await e.on()
  // Handed to a shared component.
  await e.change(page.getByRole('heading', { name: 'Ready for colection' }), 'Ready for collection')
  await expect(page.getByRole('heading', { name: 'Ready for collection' })).toBeVisible()
  // In a list in another file.
  await e.change(page.getByRole('link', { name: 'Custmers' }), 'Customers')
  await expect(page.getByRole('link', { name: 'Customers', exact: true })).toBeVisible()
  // In a package that ships built files.
  await e.change(page.getByText('closes early on Fryday'), 'The workshop closes early on Friday.')
  await expect(page.locator('#root').getByText('closes early on Friday')).toBeVisible()
  // One side of a condition, on a shared button.
  await e.change(page.getByRole('button', { name: 'Submit' }), 'Message them')
  await expect(page.getByRole('button', { name: 'Message them' })).toBeVisible()
  // Words that sit next to a number from the data.
  await e.tap(page.getByText('4 bikes in the workshop'))
  await expect(e.words).toHaveValue('bikes in the workshop')
  await e.shot('4-beside-data')
  await e.words.fill('bikes here now')
  await e.words.press('Enter')
  await expect(page.locator('#root').getByText('4 bikes here now')).toBeVisible()
})

test('says when words come from records', async ({ editor: e, page }) => {
  await e.on()
  await e.tap(page.getByText('Ines Okafor'))
  await expect(e.pop).toContainText('This comes from your records')
  await expect(e.words).toHaveCount(0)
  await e.shot('5-records')
})

test('text that looks like code stays text', async ({ editor: e, page }) => {
  await e.on()
  const odd = '</h1><script>window.hacked=1</script>{window.hacked=2}'
  await e.change(heading(page), odd)
  await expect(heading(page)).toHaveText(odd)
  expect(await page.evaluate(() => (window as unknown as { hacked?: number }).hacked)).toBeUndefined()
})

test('changes the look, and only to approved styles', async ({ editor: e, page }) => {
  await e.on()
  await e.tap(heading(page))
  await e.pop.getByText('Style').click()
  await e.pop.getByRole('group', { name: 'Text size' }).getByRole('button', { name: 'Large', exact: true }).click()
  await expect(heading(page)).toHaveClass('text-lg font-bold')
  await expect(heading(page)).toHaveCSS('font-size', '18px')
  await e.pop.getByRole('group', { name: 'Alignment' }).getByRole('button', { name: 'Center' }).click()
  await expect(heading(page)).toHaveCSS('text-align', 'center')
  await e.shot('6-style')
  await e.pop.getByRole('button', { name: 'Close' }).click()
  await e.open()
  await expect(e.sheet).toContainText('Text size of “Todays jobs” is now Large')
})

test('undoes one change and leaves the rest', async ({ editor: e, page }) => {
  await e.on()
  await e.change(heading(page), 'One')
  await e.change(page.getByText('Bikes in the workshop, and who'), 'Two')
  // Look at the page without the latest change, and back.
  await e.toast.getByRole('button', { name: 'Before' }).click()
  await expect(e.toast).toContainText('This is how it was before.')
  await expect(page.locator('#root').getByText('Bikes in the workshop, and who')).toBeVisible()
  await e.toast.getByRole('button', { name: 'After' }).click()
  await expect(page.locator('#root').getByText('Two', { exact: true })).toBeVisible()

  await e.open()
  await e.shot('7-changes')
  await e.sheet.getByRole('button', { name: 'Undo' }).first().click()
  await e.shut()
  await expect(heading(page)).toHaveText('Todays jobs')
  await expect(page.locator('#root').getByText('Two', { exact: true })).toBeVisible()
  await page.reload()
  await expect(heading(page)).toHaveText('Todays jobs')
  await expect(page.locator('#root').getByText('Two', { exact: true })).toBeVisible()
})

test('keeps a change it cannot show, and says so', async ({ editor: e, page, w }) => {
  await page.goto(`${w.app}/reports`)
  await e.on()
  await e.change(page.getByText('Nothing to show yet.'), 'Reports start next month.')
  await expect(e.toast).toContainText('once it’s live')
  await e.open()
  await expect(e.sheet).toContainText('Reports start next month.')
})

test('tapping while editing never presses the app', async ({ editor: e, page, w }) => {
  await e.on()
  await e.tap(page.getByRole('link', { name: 'Reports' }))
  expect(new URL(page.url()).pathname).toBe('/')
  await e.pop.getByRole('button', { name: 'Close' }).click()
  await e.tap(page.getByRole('button', { name: 'Submit' }))
  await expect(page.getByPlaceholder('Anything they should know')).toHaveCount(0)
  expect(w.api.deleted).toEqual([])
})

test('a link can be followed while editing, from its box', async ({ editor: e, page }) => {
  await e.on()
  const link = page.getByRole('link', { name: 'Custmers' })
  await e.tap(link)
  await expect(page).toHaveURL(`${e.w.app}/`)
  await e.shot('link')
  await e.pop.getByRole('button', { name: 'Go to this page' }).click()
  await expect(page).toHaveURL(`${e.w.app}/customers`)
  await expect(page.getByText('Ines Okafor').first()).toBeVisible()
  await expect(e.ui.getByRole('button', { name: 'Done' })).toBeVisible()
  // Now it leads to where they are.
  await e.tap(link)
  await expect(e.pop.getByRole('button', { name: 'Go to this page' })).toHaveCount(0)
  await e.pop.getByRole('button', { name: 'Close' }).click()
  // And in an app that loads each page from scratch.
  await page.evaluate(() => addEventListener('click', (ev) => { const a = (ev.target as Element).closest('a'); if (a) ev.stopImmediatePropagation() }, true))
  await e.tap(page.getByRole('link', { name: 'Jobs' }))
  await e.pop.getByRole('button', { name: 'Go to this page' }).click()
  await expect(page).toHaveURL(`${e.w.app}/`)
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Todays jobs')
  await expect(e.ui.getByRole('button', { name: 'Done' })).toBeVisible()
  await page.reload()
  await expect(e.ui.getByRole('button', { name: 'Edit page' })).toBeVisible()
})
