// What the page knows of the components around an error, as the editor build has them.
import assert from 'node:assert/strict'
import { test } from 'node:test'

const g = globalThis as any
class Xhr {
  open() {}
  send() {}
}
Object.assign(g, {
  __LEQ__: [[0, [], 'b1']], __LER__: true, XMLHttpRequest: Xhr, addEventListener() {}, location: { pathname: '/', href: 'http://app/' },
  history: { pushState() {}, replaceState() {} }, document: { querySelector: () => el },
})
// React keeps the page as parts that point at each other. This is one button with a component around it.
const el: any = {}
console.error = () => {}
await import(new URL('../runtime.js', import.meta.url).href)

test('an error comes with what its components were made with and hold, as kinds', () => {
  const live = g.__LE__
  const [JobRow, Other] = [() => {}, () => {}]
  live.r(JobRow, '4 JobRow')
  live.r(Other, '5 Other')
  const keep = [{ job: { id: 'J-1', customer: { name: 'Ines' } } }, { job: { id: 'J-2', customer: null } }].map((props) => live.c('3.1', { type: JobRow, props }))
  const hook = (v: unknown, next: unknown = null) => ({ memoizedState: v, queue: { dispatch() {} }, next })
  const root: any = { type: null, return: null, sibling: null }
  // A ref has no queue: it isn't state.
  const row = { type: JobRow, return: root, child: null, sibling: null, memoizedState: hook('typed', { memoizedState: 1, queue: null, next: hook(false) }) }
  root.child = row
  el.__reactFiber$x = row
  const e = new TypeError('x')
  e.stack = 'TypeError: x\n    at JobRow (http://app/a.js:1:1)'
  console.error(e)
  const [last] = live.recorder.all().slice(-1)
  assert.deepEqual(last.parts, [{ id: '4 JobRow', times: 2, props: '{job: {id: string, customer: null | {name: string}}}', state: ['string', 'false'] }])
  assert.ok(keep)
})
