// Asking for something in plain words, trying it, keeping it and sending it, as a person would.
import { type Editor, expect, test } from '../helpers.ts'

const chromium = ({ browserName }: { browserName: string }) => browserName !== 'chromium'
async function ask(e: Editor, words: string) {
  await e.ui.getByRole('button', { name: 'Ask', exact: true }).first().click()
  await e.pop.getByLabel('What would you like?').fill(words)
  await e.pop.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(e.pop).toBeHidden()
}

test('asks, tries it in the locked preview, replies, keeps it and sends it', async ({ editor: e, page, w, browserName }) => {
  test.setTimeout(90_000)
  await e.on()
  await e.tap(page.getByText('Ines Okafor'))
  await e.pop.getByRole('button', { name: 'Want something bigger? Ask for it' }).click()
  await expect(e.pop.getByRole('heading')).toHaveText('Change this text')
  await e.shot('ask')
  await e.pop.getByLabel('What would you like?').fill('show how late')
  await e.pop.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(e.toast).toContainText('Working on it')
  await expect(e.toast).toContainText('Ready to look at: show how late', { timeout: 30_000 })
  // Nothing on the live page moved.
  await expect(page.locator('#root').getByText('(call them)')).toHaveCount(0)
  await e.toast.getByRole('button', { name: 'See it' }).click()
  await expect(e.sheet).toContainText('Late bikes now say to call the customer.')
  await e.shot('ask-ready')

  if (browserName !== 'chromium') {
    // Nothing to press that wouldn't work, and why.
    await expect(e.sheet).toContainText('You have to look at this before you can add it, and this browser can’t show it. Open the editor in Chrome or Edge')
    await expect(e.sheet.getByRole('link', { name: 'Try it' })).toHaveCount(0)
    await expect(e.sheet.getByRole('button', { name: 'Add to my changes' })).toHaveCount(0)
    await expect(e.sheet.getByRole('button', { name: 'Remove' })).toBeVisible()
    return
  }
  await e.sheet.getByRole('button', { name: 'Add to my changes' }).click()
  await expect(e.sheet.getByRole('alert')).toHaveText('Look at it first. Press Try it, and then you can add it.')
  await e.tryIt(async (tab) => {
    await expect(tab.frameLocator('iframe').getByText('(call them)').first()).toBeVisible()
    await tab.screenshot({ path: `shots/${e.project}-ask-preview.png` })
  })
  await expect(e.sheet).not.toContainText('Try it first')

  // Nearly right. The next result has to be looked at too, and then it's the only one.
  await e.sheet.getByRole('button', { name: 'Nearly, but…' }).click()
  await expect(e.pop.getByRole('heading')).toHaveText('Nearly, but…')
  await e.shot('reply')
  await e.pop.getByLabel('What should be different?').fill('say it shorter')
  await e.pop.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(e.toast).toContainText('Ready to look at: show how late', { timeout: 30_000 })
  await e.toast.getByRole('button', { name: 'See it' }).click()
  await expect(e.sheet).toContainText('Then: say it shorter')
  await expect(e.sheet).toContainText('Try it first. Then you can add it.')
  await expect(e.sheet.getByRole('link', { name: 'Try it' })).toHaveCount(1)
  await e.shot('reply-ready')
  await e.tryIt(async (tab) => {
    await expect(tab.frameLocator('iframe').getByText('(call)').first()).toBeVisible()
    await expect(tab.frameLocator('iframe').getByText('(call them)')).toHaveCount(0)
  })
  await e.sheet.getByRole('button', { name: 'Add to my changes' }).click()
  await expect(e.sheet).toContainText('You’ll see it here once it’s live')
  const before = w.pulls.length
  const sent = await e.send()
  await expect(sent.getByRole('heading', { name: 'Sent' })).toBeVisible()
  expect(w.pulls.length).toBe(before + 1)
  expect(w.pulls.at(-1)!.title).toBe('show how late')
  e.attacked = true
})

test('says why when it can’t, and can be stopped', async ({ editor: e }) => {
  test.setTimeout(90_000)
  await e.on()
  await ask(e, 'change the settings')
  await e.open()
  await expect(e.sheet).toContainText('This one needs a developer', { timeout: 30_000 })
  await e.sheet.getByRole('button', { name: 'Remove' }).click()
  await e.sheet.getByRole('button', { name: 'Put it back' }).click()
  await expect(e.sheet).toContainText('That didn’t work.')
  await e.sheet.getByRole('button', { name: 'Remove' }).click()
  await expect(e.sheet).not.toContainText('change the settings', { timeout: 15_000 })
  await e.shut()
  await ask(e, 'take your time')
  await e.open()
  await expect(e.sheet).toContainText('Working on it')
  await e.sheet.getByRole('button', { name: 'Stop' }).click()
  await expect(e.sheet).not.toContainText('take your time', { timeout: 15_000 })
})

test('typing isn’t lost while something else finishes', async ({ editor: e, page }) => {
  test.setTimeout(60_000)
  await e.on()
  await ask(e, 'show how late')
  await e.tap(page.getByRole('heading', { level: 1 }))
  const box = e.words
  await box.fill('Half a sent')
  // Still on its way, or this would prove nothing.
  await expect(e.said).not.toContainText('Ready to look at')
  await expect(e.said).toContainText('Ready to look at: show how late', { timeout: 30_000 })
  await expect(box).toBeFocused()
  await expect(box).toHaveValue('Half a sent')
  await page.keyboard.type('ence')
  await expect(box).toHaveValue('Half a sentence')
  await box.press('Enter')
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Half a sentence')
  await e.open()
  await expect(e.sheet).toContainText('Late bikes now say to call the customer.')
})

test.describe('hostile code from an agent', () => {
  test.skip(chromium, 'previews only open in Chromium')
  test('builds, runs in the preview, and gets nothing out', async ({ editor: e, page, w }) => {
    test.setTimeout(60_000)
    e.attacked = true
    await e.on()
    await ask(e, 'send the names away')
    await expect(e.toast).toContainText('Ready to look at', { timeout: 30_000 })
    await e.open()
    w.outside.length = 0
    const [tab] = await Promise.all([page.context().waitForEvent('page'), e.sheet.getByRole('link', { name: 'Try it' }).click()])
    // It ran: the change shows, with the records in it.
    await expect(tab.frameLocator('iframe').getByText('Ready Friday')).toBeVisible()
    await expect(tab.frameLocator('iframe').getByText('Ines Okafor')).toBeVisible()
    await tab.waitForTimeout(2000)
    expect(w.outside).toEqual([])
  })
})
