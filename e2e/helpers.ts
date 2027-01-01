import { test as base, expect, type Locator, type Page } from '@playwright/test'
import { type World, world } from './fixture.ts'

export { expect }

/** Each file gets its own gate, repo and API. Each test gets its own person, so lists don't mix. */
export const test = base.extend<{ editor: Editor; person: string }, { w: World }>({
  w: [
    async ({}, use, info) => {
      const w = await world({ port: 4600 + info.parallelIndex })
      await use(w)
      w.close()
    },
    { scope: 'worker' },
  ],
  person: async ({}, use, info) => use(`p${info.testId.replace(/\W/g, '')}@example.com`),
  editor: async ({ w, page, person }, use, info) => {
    const e = new Editor(page, w, info.project.name)
    await e.signIn(person)
    await use(e)
    if (!e.attacked) expect(e.errors, 'errors on the page').toEqual([])
  },
})

export class Editor {
  readonly page: Page
  readonly w: World
  readonly project: string
  readonly errors: string[] = []
  /** Set by tests that attack the page: the browser reporting what it stopped is the point there. */
  attacked = false
  constructor(page: Page, w: World, project: string) {
    this.page = page
    this.w = w
    this.project = project
    page.on('pageerror', (e) => this.errors.push(e.message))
    page.on('console', (m) => {
      // Blocked by the site's own content policy, or an error React reports.
      if (m.type() === 'error' && /content.security.policy|react|uncaught/i.test(m.text())) this.errors.push(m.text())
    })
  }
  get ui() {
    return this.page.locator('live-edit')
  }
  get pop() {
    return this.ui.locator('.pop')
  }
  get sheet() {
    return this.ui.locator('.sheet')
  }
  /** What a screen reader is told without the focus moving. */
  get said() {
    return this.ui.getByRole('status')
  }
  get words() {
    return this.pop.getByLabel('Words on the page')
  }
  get toast() {
    return this.ui.locator('.toast')
  }
  async signIn(person: string) {
    await this.page.goto(this.w.invite(person, 'Ana Ruiz'))
    await this.page.getByRole('button', { name: 'Sign in' }).click()
    await this.page.getByRole('button', { name: 'Edit the site' }).click()
    await this.page.waitForURL(`${this.w.app}/`)
    await expect(this.ui.getByRole('button', { name: 'Edit page' })).toBeVisible()
  }
  async on() {
    await this.ui.getByRole('button', { name: 'Edit page' }).click()
  }
  async off() {
    await this.ui.getByRole('button', { name: 'Done' }).click()
  }
  async tap(what: Locator) {
    await what.click()
    await expect(this.pop).toBeVisible()
  }
  /** Taps some text and types over it. */
  async change(what: Locator, to: string) {
    await this.tap(what)
    await this.pop.getByRole('textbox').first().fill(to)
    await this.pop.getByRole('button', { name: 'Change', exact: true }).click()
    await expect(this.pop).toBeHidden()
  }
  async open() {
    await this.ui.getByRole('button', { name: /^Changes/ }).click()
    await expect(this.sheet).toBeVisible()
  }
  async shut() {
    await this.sheet.getByRole('button', { name: 'Close' }).click()
  }
  /** Presses Send on the page and then on the gate's own page. */
  async send(): Promise<Page> {
    const [tab] = await Promise.all([this.page.context().waitForEvent('page'), this.sheet.getByRole('link', { name: /^Send/ }).click()])
    await tab.getByRole('button', { name: 'Send' }).click()
    return tab
  }
  /** Opens a request's result, and comes back to the list, which then knows. */
  async tryIt(then: (tab: Page) => Promise<void>) {
    const [tab] = await Promise.all([this.page.context().waitForEvent('page'), this.sheet.getByRole('link', { name: 'Try it' }).click()])
    await then(tab)
    await tab.close()
    // Here every window always has the focus, so the browser doesn't say that this one got it back.
    await this.page.evaluate(() => window.dispatchEvent(new Event('focus')))
  }
  async shot(name: string) {
    const from = this.errors.length
    await this.page.screenshot({ path: `shots/${this.project}-${name}.png` })
    // The test runner hides the caret with its own style, which the page's policy refuses in Safari.
    this.errors.splice(from, this.errors.length, ...this.errors.slice(from).filter((m) => !/apply a stylesheet/.test(m)))
  }
}
