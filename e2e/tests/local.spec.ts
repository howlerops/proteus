// The trial from the install guide, as someone does it on their own machine: one command, one link,
// one change. Also the only browser test that runs on a Mac.
import { spawn } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test } from '@playwright/test'
import { serve } from '@workshop/server'
import { gateBinary } from '../fixture.ts'

const root = join(import.meta.dirname, '../..')
const web = 'examples/workshop/apps/web'
const page = join(root, web, 'src/routes/index.tsx')

test('the trial on someone’s own machine, from the command to a change that stays', async ({ page: tab }, info) => {
  const api = await serve(0)
  const data = mkdtempSync(join(tmpdir(), 'proteus-local-'))
  const port = 4690 + info.parallelIndex
  const gate = spawn(gateBinary, ['local', '--repo', '.', '--editor', `${web}/dist-live-edit`, '--overlay', 'packages/overlay/dist/overlay.js', '--data', data, '--port', String(port), '--proxy', `/graphql=http://127.0.0.1:${api.port}`], { cwd: root })
  const errors: string[] = []
  tab.on('pageerror', (e) => errors.push(e.message))
  try {
    let [out, err] = ['', '']
    gate.stderr.on('data', (d) => (err += d))
    const link = await new Promise<string>((ok, fail) => {
      gate.stdout.on('data', (d) => out.includes('minutes') || !(out += d).includes('minutes') || ok(/http\S+/.exec(out)![0]))
      gate.once('exit', () => fail(new Error(err)))
    })
    expect(err, 'nothing odd on starting').toMatch(/^listening on 127\.0\.0\.1:\d+\n$/)
    const before = readFileSync(page, 'utf8')
    await tab.goto(link)
    await tab.getByRole('button', { name: 'Sign in' }).click()
    await tab.getByRole('button', { name: 'Edit the site' }).click()
    const ui = tab.locator('live-edit')
    await ui.getByRole('button', { name: 'Edit page' }).click()
    await expect(tab.getByText('Ines Okafor'), 'the app’s own API answers').toBeVisible()

    const title = tab.getByRole('heading', { level: 1 })
    await title.click()
    await ui.locator('.pop').getByLabel('Words on the page').fill('Today’s jobs')
    await ui.locator('.pop').getByRole('button', { name: 'Change', exact: true }).click()
    await expect(title).toHaveText('Today’s jobs')
    await tab.reload()
    await expect(title).toHaveText('Today’s jobs')

    await ui.getByRole('button', { name: 'Edit page' }).click()
    await ui.getByRole('button', { name: /^Changes/ }).click()
    const list = ui.locator('.sheet')
    await expect(list).toContainText('is now “Today’s jobs”')
    await expect(list).toContainText('Your test so far')
    await expect(list.getByRole('link', { name: /^Send/ })).toHaveCount(0)
    expect(readFileSync(page, 'utf8'), 'the code is left alone').toBe(before)
    await list.getByRole('button', { name: /^Undo/ }).click()
    await expect(title).toHaveText('Todays jobs')
    expect(errors).toEqual([])
  } finally {
    gate.removeAllListeners('exit')
    gate.kill()
    api.close()
    rmSync(data, { recursive: true })
  }
})
