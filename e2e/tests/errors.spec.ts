// The app breaks while somebody uses it, for real: in the browser's own words, with React's own stack.
import { type World, world } from '../fixture.ts'
import { type Editor, expect, test as base } from '../helpers.ts'

const agent = [process.execPath, `${import.meta.dirname}/../agent/agent.ts`]
const test = base.extend<{}, { w: World }>({
  w: [
    async ({}, use, info) => {
      const w = await world({ port: 4660 + info.parallelIndex, ask: { agent: undefined, errors: true, harnesses: [{ id: 'one', name: 'The first', command: agent }, { id: 'two', name: 'The second', command: agent }] } })
      await use(w)
      w.close()
    },
    { scope: 'worker' },
  ],
})

/** The server has a job without a customer, which the app never thought of. */
async function breaks(e: Editor) {
  e.attacked = true
  await e.page.route('**/graphql', async (r) => {
    const res = await r.fetch()
    const body = await res.json()
    for (const j of (body.data?.jobs ?? []).slice(1, 2)) j.customer = null
    await r.fulfill({ response: res, json: body })
  })
  await e.page.reload()
  await expect(e.toast).toContainText('Something went wrong on this page.')
}

test('an error is told of, with what led to it and none of the names, and somebody asks for a fix', async ({ editor: e }) => {
  await breaks(e)
  await e.shot('error-told')
  await e.toast.getByRole('button', { name: 'Get it fixed' }).click()
  await expect(e.pop.getByRole('heading')).toHaveText('Something went wrong')
  await e.pop.getByText('See what goes along').click()
  const along = e.pop.locator('pre')
  // Each browser says it in its own words.
  await expect(along).toContainText(/TypeError: .*(null|undefined)/)
  await expect(along).toContainText(/asked POST \/graphql for Jobs: 200/)
  await expect(along).toContainText('customer: null | {id: string, name: string}')
  await expect(along).toContainText(/component \[\d+ JobRow\], made \d+ times with \{job: /)
  await expect(along).not.toContainText('bottom_frame')
  await expect(along).not.toContainText(/Ines|Okafor/)
  await e.shot('error-box')
  await e.pop.getByRole('button', { name: 'The second' }).click()
  await e.pop.getByLabel(/^What were you doing/).fill('show how late')
  const sent = e.page.waitForRequest('**/__live/api/ask')
  const shown = await along.textContent()
  await e.pop.getByRole('button', { name: 'Ask for a fix' }).click()
  expect((await sent).postDataJSON()).toMatchObject({ by: 'two', report: shown })
  await e.on()
  await expect(e.toast).toContainText('Ready to look at: show how late', { timeout: 30_000 })
})

test('it can be copied for a developer instead', async ({ editor: e, browserName }) => {
  test.skip(browserName !== 'chromium', 'only Chromium lets a test read what was copied')
  await e.page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await breaks(e)
  await e.toast.getByRole('button', { name: 'Get it fixed' }).click()
  await e.pop.getByRole('button', { name: 'Copy it for a developer' }).click()
  await expect(e.pop.getByRole('button', { name: 'Copied' })).toBeVisible()
  const text = await e.page.evaluate(() => navigator.clipboard.readText())
  expect(text).toMatch(/Find the cause in this repo and fix it[^]*is the component JobRow, in examples\/workshop\/apps\/web\/src\/features\/job-row\.tsx:\d+/)
})

test('a page that works says nothing, and works as it did', async ({ editor: e, page }) => {
  await expect(page.getByText('Ines Okafor')).toBeVisible()
  await page.getByRole('button', { name: 'Submit' }).click()
  await expect(page.getByLabel('Note for the customer')).toBeVisible()
  await expect(e.toast).toHaveCount(0)
})
