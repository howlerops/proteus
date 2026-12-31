import { expect, test } from '../helpers.ts'

test('sends the chosen changes as one pull request', async ({ editor: e, page, w }) => {
  const before = w.pulls.length
  await e.on()
  await e.change(page.getByRole('heading', { level: 1 }), "Today's jobs")
  await e.change(page.getByRole('heading', { name: 'Ready for colection' }), 'Ready for collection')
  await e.change(page.getByText('Tell people when'), 'Not this one yet')
  await e.open()
  await e.sheet.getByLabel('Not this one yet').uncheck()
  await expect(e.sheet.getByRole('link', { name: 'Send 2' })).toBeVisible()
  const tab = await e.send()
  await expect(tab.getByRole('heading', { name: 'Sent' })).toBeVisible()
  await tab.close()

  expect(w.pulls.length).toBe(before + 1)
  const pull = w.pulls.at(-1)!
  expect(pull.base).toBe('main')
  expect(pull.body).toContain("| `/` | `Todays jobs` | `Today's jobs` |")
  // One commit each, by the person who made them, touching nothing else.
  expect(w.git('log', '--format=%an: %s', `main..${pull.head}`).split('\n')).toEqual([
    'Ana Ruiz: Change “Ready for colection” to “Ready for collection”',
    "Ana Ruiz: Change “Todays jobs” to “Today's jobs”",
  ])
  const diff = w.git('diff', '-U0', 'main', pull.head).split('\n').filter((l) => /^[+-][^+-]/.test(l)).map((l) => l.replace(/\s+/g, ' '))
  expect(diff).toEqual([
    '- <h1 className="text-3xl font-bold">Todays jobs</h1>',
    '+ <h1 className="text-3xl font-bold">Today\'s jobs</h1>',
    '- title="Ready for colection"',
    '+ title="Ready for collection"',
  ])
  // A pipeline can check the same thing for itself.
  expect(w.cli('check', '--repo', w.remote, 'main', pull.head)).toEqual({ code: 0, out: '{"level":"words","why":null}\n' })

  // They keep seeing what they sent, and the third change is still theirs to send.
  await page.reload()
  await expect(page.getByRole('heading', { level: 1 })).toHaveText("Today's jobs")
  await e.on()
  await e.open()
  await expect(e.sheet).toContainText('2 sent')
  await expect(e.sheet.getByRole('link', { name: 'Send 1' })).toBeVisible()
  await e.shot('8-sent')
})

test('a new release drops what landed and flags what clashes', async ({ editor: e, page, w }) => {
  const file = 'examples/workshop/apps/web/src/routes/index.tsx'
  await e.on()
  await e.change(page.getByText('Tell people when'), 'Tell them when it is done.')
  await e.change(page.getByText('Bikes in the workshop, and who'), 'Who is waiting today.')

  // A developer changes one of the same lines before it is sent.
  const next = w.develop(file, (t) => t.replace('Tell people when their bike is done.', 'Text people when their bike is ready.'))
  await e.open()
  const tab = await e.send()
  await expect(tab.getByRole('alert')).toContainText('A developer has changed the same part')
  await tab.close()

  // Their release goes out. The build here is the same, since only the source text matters to the list.
  await w.release(next)
  await page.reload()
  await e.on()
  await e.open()
  await expect(e.sheet).toContainText('Someone else changed this to “Text people when their bike is ready.”')
  await e.shot('9-clash')
  await e.sheet.getByRole('button', { name: 'Keep mine' }).click()
  await expect(e.sheet.getByRole('link', { name: 'Send 2' })).toBeVisible()
  const sent = await e.send()
  await expect(sent.getByRole('heading', { name: 'Sent' })).toBeVisible()
  expect(w.git('show', `${w.pulls.at(-1)!.head}:${file}`)).toContain('Tell them when it is done.')
})

for (const policy of ['with', 'without']) {
  test(`the app's page can't press Send, ${policy} a policy of its own`, async ({ editor: e, page, w }) => {
    if (policy === 'without') {
      // Most sites have no strict policy. The gate has to hold by itself.
      await page.route(`${w.app}/`, async (r) => {
        const res = await r.fetch()
        const headers = { ...res.headers() }
        delete headers['content-security-policy']
        await r.fulfill({ response: res, headers })
      })
      await page.reload()
    }
    const before = w.pulls.length
    await e.on()
    await e.change(page.getByRole('heading', { level: 1 }), 'Mine')
    // Everything a hostile script on the page could try with the person's own cookies.
    const got = await page.evaluate(async (gate) => {
      const out: Record<string, string> = {}
      const text = (p: Promise<Response>) => p.then((r) => r.text(), () => 'blocked')
      out.read = await text(fetch(`${gate}/send`, { credentials: 'include' }))
      await text(fetch(`${gate}/send`, { method: 'POST', credentials: 'include', mode: 'no-cors', body: new URLSearchParams({ pick: '1', version: '1', token: 'x' }) }))
      const f = document.createElement('iframe')
      f.src = `${gate}/send`
      document.body.append(f)
      await new Promise((ok) => setTimeout(ok, 500))
      try {
        out.frame = f.contentDocument?.querySelector('button') ? 'readable' : 'empty'
      } catch {
        out.frame = 'blocked'
      }
      f.remove()
      return out
    }, w.gate)
    expect(got.read).toBe('blocked')
    expect(got.frame).not.toBe('readable')
    expect(w.pulls.length).toBe(before)

    // Nor with a form that takes the whole tab there: the gate checks where the form came from.
    const answer = page.waitForResponse((r) => r.url() === `${w.gate}/send` && r.request().method() === 'POST', { timeout: 1500 }).catch(() => undefined)
    await page.evaluate((gate) => {
      const f = document.createElement('form')
      f.method = 'post'
      f.action = `${gate}/send`
      document.body.append(f)
      f.submit()
    }, w.gate).catch(() => {})
    const res = await answer
    if (policy === 'without') expect(res?.status()).toBe(403)
    expect(w.pulls.length).toBe(before)
    // The browser reports what it stopped. That is the point here.
    e.errors.length = 0
  })
}

test('a list that changed after the page was opened is not sent', async ({ editor: e, page, w }) => {
  const before = w.pulls.length
  await e.on()
  await e.change(page.getByRole('heading', { level: 1 }), 'First words')
  await e.open()
  const [tab] = await Promise.all([page.context().waitForEvent('page'), e.sheet.getByRole('link', { name: /^Send/ }).click()])
  await expect(tab.getByText('First words')).toBeVisible()
  await e.shut()
  await e.change(page.getByRole('heading', { level: 1 }), 'Swapped words')
  await tab.getByRole('button', { name: 'Send' }).click()
  await expect(tab.getByRole('alert')).toContainText('Your list changed')
  await expect(tab.getByText('Swapped words')).toBeVisible()
  expect(w.pulls.length).toBe(before)
})

test('signed-out visitors get the normal site and no editor', async ({ page, w }) => {
  await page.goto(w.app)
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Todays jobs')
  await expect(page.locator('live-edit')).toHaveCount(0)
  for (const path of ['start.js', 'patch.js', 'overlay.js', 'anything']) expect((await page.request.get(`${w.app}/__live/${path}`)).status()).toBe(404)
  expect((await page.request.get(`${w.app}/__live/api/state`)).status()).toBe(401)
})

test('both builds ask the API for the same things', async ({ editor: e, page, browser, w }) => {
  // React's development build doubles some work in strict mode. The editor build must not.
  await expect(page.getByText('Ines Okafor')).toBeVisible()
  const count = async (go: () => Promise<unknown>) => {
    const from = w.api.seen.length
    await go()
    return w.api.seen.length - from
  }
  const edit = await count(async () => {
    await page.reload()
    await expect(page.getByText('Ines Okafor')).toBeVisible()
    await page.waitForTimeout(300)
  })
  const other = await browser.newContext()
  const p = await other.newPage()
  const normal = await count(async () => {
    await p.goto(w.app)
    await expect(p.getByText('Ines Okafor')).toBeVisible()
    await p.waitForTimeout(300)
  })
  await other.close()
  expect(edit).toBe(normal)
  expect(e.project).toBeTruthy()
})
