// Signing in with a company account, as someone in a browser does it, from the first page to the last.
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test as base, expect } from '@playwright/test'
import { type World, world } from '../fixture.ts'
import { type Provider, provider } from '../provider.ts'
import { ageSessions } from '../rules/client.ts'

const test = base.extend<object, { site: { w: World; p: Provider } }>({
  site: [
    async ({}, use, info) => {
      const port = 4650 + info.parallelIndex
      const tmp = mkdtempSync(join(tmpdir(), 'proteus-company-'))
      const p = await provider(`http://gate.localhost:${port}/signin/back`)
      writeFileSync(join(tmp, 'secret'), p.secret)
      p.page = true
      const w = await world({ port, args: ['--oidc-issuer', p.issuer, '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, 'secret')] })
      await use({ w, p })
      w.close()
      p.close()
      rmSync(tmp, { recursive: true })
    },
    { scope: 'worker' },
  ],
})

test('in with a company account, out, and in again where the editor was left', async ({ site: { w, p }, page }, info) => {
  const email = `ana${info.project.name}@example.com`
  w.invite(email, 'Ana')
  p.user = { sub: `acct-${info.project.name}`, email, email_verified: true }
  const signIn = async () => {
    await page.getByRole('link', { name: 'Sign in' }).click()
    await expect(page.getByRole('heading', { name: 'Acme accounts' })).toBeVisible()
    await page.getByRole('link', { name: 'Continue as Ana' }).click()
    await expect(page.getByRole('heading', { name: 'Hello, Ana' })).toBeVisible()
  }
  await page.goto(w.gate)
  await page.screenshot({ path: `shots/${info.project.name}-company.png` })
  await signIn()
  // Nothing of the trip stays on the address.
  expect(page.url()).toBe(`${w.gate}/`)
  await page.getByRole('button', { name: 'Edit the site' }).click()
  const ui = page.locator('live-edit')
  await ui.getByRole('button', { name: 'Edit page' }).click()
  await page.getByRole('heading', { level: 1 }).click()
  await ui.locator('.pop').getByLabel('Words on the page').fill('Kept')
  await ui.locator('.pop').getByRole('button', { name: 'Change', exact: true }).click()
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Kept')

  // The two hours run out. The card in the app goes straight to the provider.
  ageSessions(w.data, email, (s) => (s.ends = s.door === 'app' ? Math.floor(Date.now() / 1000) + 4 : 1))
  await page.evaluate(() => dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })))
  const [tab] = await Promise.all([page.context().waitForEvent('page', { timeout: 20_000 }), ui.getByRole('link', { name: 'Sign in again' }).click({ timeout: 20_000 })])
  await tab.getByRole('link', { name: 'Continue as Ana' }).click()
  await tab.getByRole('button', { name: 'Edit the site' }).click()
  await expect(tab.getByRole('heading', { level: 1 })).toHaveText('Kept')

  // Signing out ends it everywhere, and leaves everyone's page.
  await page.goto(w.gate)
  await page.getByRole('button', { name: 'Sign out' }).click()
  await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible()
  await expect(tab.getByRole('heading', { level: 1 })).toHaveText('Todays jobs')
  await expect(tab.locator('live-edit')).toHaveCount(0)
})

test('a company account that isn’t on the list sees what a stranger sees', async ({ site: { w, p }, page }) => {
  p.user = { sub: 'acct-stranger', email: 'stranger@example.com', email_verified: true }
  await page.goto(`${w.gate}/signin/company`)
  await page.getByRole('link', { name: 'Continue as Ana' }).click()
  await expect(page.getByRole('heading', { name: 'Nothing here' })).toBeVisible()
  await page.goto(w.app)
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  await expect(page.locator('live-edit')).toHaveCount(0)
  expect(await page.content()).not.toContain('__live')
})
