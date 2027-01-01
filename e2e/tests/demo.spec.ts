import { createReadStream, existsSync } from 'node:fs'
import http from 'node:http'
import { extname, join } from 'node:path'
import { expect, test } from '@playwright/test'

const dist = join(import.meta.dirname, '../../demo/dist')
const types: Record<string, string> = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.wasm': 'application/wasm' }
let server: http.Server
let at: string

test.beforeAll(async () => {
  test.skip(!existsSync(dist), 'run pnpm demo first')
  server = http.createServer((req, res) => {
    // An odd base path and an opaque origin, as when a page is shown inside someone else's frame.
    const path = new URL(req.url!, 'http://x').pathname.replace(/^\/some\/where\//, '/')
    const file = join(dist, path === '/' ? 'index.html' : path)
    if (!file.startsWith(dist) || !existsSync(file)) return void res.writeHead(404).end()
    res.writeHead(200, { 'content-type': types[extname(file)] ?? 'text/plain', 'access-control-allow-origin': '*', 'content-security-policy': 'sandbox allow-scripts' })
    createReadStream(file).pipe(res)
  })
  await new Promise<void>((ok) => server.listen(0, '127.0.0.1', ok))
  at = `http://127.0.0.1:${(server.address() as { port: number }).port}/some/where/`
})
test.afterAll(() => void server?.close())

test('the demo works with no server behind it', async ({ page }, info) => {
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.goto(at)
  const ui = page.locator('live-edit')
  await ui.getByRole('button', { name: 'Edit page' }).click()
  await page.getByRole('heading', { level: 1 }).click()
  await ui.getByLabel('Words on the page').fill("Today's jobs")
  await page.screenshot({ path: `shots/${info.project.name}-demo-1.png` })
  await ui.getByRole('button', { name: 'Change', exact: true }).click()
  await expect(page.getByRole('heading', { level: 1 })).toHaveText("Today's jobs")

  // A second one, in a list this time, and then the first one taken back.
  const typo = page.getByRole('link', { name: 'Custmers' })
  await typo.click()
  await ui.getByLabel('Words on the page').fill('Customers')
  await ui.getByRole('button', { name: 'Change', exact: true }).click()
  await expect(page.getByRole('link', { name: 'Customers', exact: true })).toBeVisible()
  await expect(page.getByRole('heading', { level: 1 })).toHaveText("Today's jobs")
  await ui.getByRole('button', { name: 'Undo', exact: true }).click()
  await expect(typo).toBeVisible()
  await expect(page.getByRole('heading', { level: 1 })).toHaveText("Today's jobs")

  await ui.getByRole('button', { name: /^Changes/ }).click()
  await ui.getByRole('button', { name: 'Send 1' }).click()
  await expect(page.locator('#request')).toContainText('+ <h1 className="text-3xl font-bold">Today\'s jobs</h1>')
  await page.screenshot({ path: `shots/${info.project.name}-demo-2.png` })
  expect(errors).toEqual([])
})
