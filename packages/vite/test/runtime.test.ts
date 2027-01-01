// What runs in the page: it takes the person's changes in, and one it can't use must not cost them the page.
import assert from 'node:assert/strict'
import { before, test } from 'node:test'
import { loadCore } from '../src/core.ts'

interface Live {
  have(): Record<string, string[]>
  version(): number
  build(): string
  drain(): void
  jsx(file: number): Record<string, unknown>
}
type Scope = Record<string, any>
type Patch = [file: number, names: string[], data: boolean, make: (S: Scope) => Scope]
const page = globalThis as unknown as { __LEQ__?: unknown[]; __LE__: Live }
const send = (version: number, list: Patch[]) => {
  page.__LEQ__!.push([version, list, 'b1'])
  page.__LE__.drain()
}
/** A module as the editor build has it. */
const load = (js: string, file: number) => import(`data:text/javascript,${encodeURIComponent(loadCore().instrument(js, 'a.js', file, 'data:text/javascript,'))}`) as Promise<Scope>

before(async () => {
  // The first script on the page: it only says which build this is.
  page.__LEQ__ = [[0, [], 'b1']]
  // One change is here before the app, and it is broken.
  page.__LEQ__.push([3, [[9, ['broken'], true, () => { throw new Error('not here') }]], 'b1'])
  await import(new URL('../runtime.js', import.meta.url).href)
})

test('a change that fails leaves its own part as it was, and the rest go in', async (t) => {
  const warned = t.mock.method(console, 'warn', () => {})
  assert.equal(page.__LE__.build(), 'b1')
  const m = await load('export const broken = "as built"; export const fine = "as built"', 9)
  assert.equal(m.broken, 'as built')
  const other = await load('export const label = "as built"', 10)
  send(4, [[9, ['broken'], true, () => { throw new Error('still not') }], [10, ['label'], true, () => ({ label: 'changed' })]])
  assert.deepEqual([m.broken, other.label, page.__LE__.version()], ['as built', 'changed', 4])
  // Only what really changed has to be put back later.
  assert.deepEqual(page.__LE__.have(), { 10: ['label'] })
  assert.equal(warned.mock.callCount(), 2)
})

test('a component keeps what its module hung on it, also when it is put back', async () => {
  const m = await load('export function Card() { return "Bike" }\nCard.Title = () => "t"\nCard.displayName = "Card"', 11)
  const { Title } = m.Card
  send(5, [[11, ['Card'], false, () => ({ Card: function Card() { return 'Cycle' } })]])
  assert.deepEqual([m.Card(), m.Card.Title, m.Card.displayName], ['Cycle', Title, 'Card'])
  send(6, [[11, ['Card'], false, () => ({ Card: function Card() { return 'Bike' } })]])
  assert.deepEqual([m.Card(), m.Card.Title], ['Bike', Title])
})

test('JSX is made the way the file’s own is', async () => {
  assert.equal(typeof page.__LE__.jsx(1).createElement, 'function')
  assert.equal(typeof page.__LE__.jsx(1).jsx, 'function')
  const own = 'data:text/javascript,export const jsx = "theirs"//jsx-runtime'
  await load(`import { jsx } from ${JSON.stringify(own)};\nexport const a = 1`, 12)
  assert.equal(page.__LE__.jsx(12).jsx, 'theirs')
  assert.notEqual(page.__LE__.jsx(1).jsx, 'theirs')
})

test('a change from another release is left alone', async () => {
  const m = await load('export const a = 1', 13)
  page.__LEQ__!.push([7, [[13, ['a'], true, () => ({ a: 2 })]], 'b2'])
  page.__LE__.drain()
  assert.equal(m.a, 1)
})
