// What leaves the page when somebody asks for a fix. Each thing here that's a person's must be gone from it.
import assert from 'node:assert/strict'
import { beforeEach, test } from 'node:test'
import { document, FakeElement, location, reset } from './dom.ts'
import type { Entry, Recorder } from '../src/types.ts'

const { op, shape, tell } = await import('../../vite/recorder.js' as string)
const { cleaner, report, sameAs, wordsOf } = await import('../src/report.ts')

const CODE = wordsOf([
  `function JobRow({job}){return job.customer.name.split(" ")} function JobsPage(){} const Mark = 1, Will = will + may, Sandra, balance, login, email, note, search, link, error, url = '/graphql', id = { q: 1 }, status = "open"; console.warn("Slow answer for", job); gql\`query Jobs($q: String) { jobs(filter: $q) { id customer { name } } }\``,
  'Cannot read properties of null (reading \\nname) TypeError graphql api on the job with no customer is broken Late jobs /reports',
])
/** The recorder with these things in it. */
const having = (all: Entry[]) => ({ shape, op, told: () => tell(all, undefined, [...document.querySelectorAll('input')].map((f: { value: string }) => f.value)) }) as Recorder
const rec = having([])
const at = { route: '/jobs' }
const asked = (e: object): Entry => ({ ...at, at: 1000, kind: 'asked', method: 'POST', to: new URL('http://app/graphql'), status: 200, took: 12.4, bad: false, ...e }) as Entry
const jobs = { data: { jobs: [{ id: 'J-20417', customer: { name: 'Ines Okafor', phone: '555-010-7788' } }, { id: 'J-20418', customer: null }] } }
const call = (variables: object, answer: unknown, more = {}) => asked({ body: JSON.stringify({ query: 'query Jobs($q: String) { jobs(filter: $q, owner: "Ines") { id customer { name } } }', variables }), answer: JSON.stringify(answer), ...more })
/** About the last of them. */
const of = (all: Entry[]) => report(having(all), all, CODE, all.at(-1))
const boom = (message: string, more = {}): Entry => ({ ...at, at: 1400, kind: 'error', how: 'not caught', error: { name: 'TypeError', message, stack: `TypeError: ${message}\n    at JobRow (http://app/a.js:1:2)\n    at Array.map (<anonymous>)\n    at JobsPage (http://app/a.js:1:9)` }, parts: [], ...more })

beforeEach(() => {
  reset()
  location.href = 'http://app/jobs'
})

test('tells the story: what was pressed, what was asked and what came back, and the error, in order', () => {
  const error = boom("Cannot read properties of null (reading 'name')", { parts: [{ id: '10 JobRow', times: 2, props: '{job: {id: string, customer: null}}', state: ['false'] }] })
  const { text, what } = of([{ ...at, at: 400, kind: 'did', what: 'pressed', tag: 'button', mark: '3.1' }, call({ q: 'Ines Okafor' }, jobs), error])
  assert.equal(what, "TypeError: Cannot read properties of null (reading 'name')")
  assert.deepEqual(text.split('\n'), [
    '1.0 s before: pressed <button> [3.1]',
    '0.4 s before: asked POST /graphql for Jobs: 200, after 12 ms',
    '  query: query Jobs($q: String) { jobs(filter: $q, …") { id customer { name } } }',
    '  variables: {q: string}',
    '  answer: {…: {jobs: [2 × {id: string, customer: null | {name: string, …: string}}]}}',
    "NOW, and this is what they ask about: error, not caught: TypeError: Cannot read properties of null (reading 'name')",
    '  functions, innermost first: JobRow < JobsPage',
    '  component [10 JobRow], made 2 times with {job: {id: string, customer: null}}',
    '  component [10 JobRow] holds the state false',
  ])
})

const text = (all: Entry[], about?: Entry) => report(having(all), all, CODE, about).text

test('a name from a record never leaves, also where it stands in an error, a log line or an address', () => {
  const page = { ...at, at: 1, kind: 'went', to: '/jobs/J-20417/ines-okafor' } as Entry
  const log = { ...at, at: 2, kind: 'log', level: 'warn', text: 'Slow answer for Ines Okafor (ines@bikes.test), 555-010-7788, job 20417, Mark Bell' } as Entry
  const error = boom('Ines Okafor is not a function')
  const api = asked({ method: 'GET', to: new URL('https://api.bikes.test/customers/20417?phone=5550107788&q=Ines'), answer: JSON.stringify({ owner: 'Mark Bell' }) })
  const all = text([page, log, api, call({ q: 'Ines' }, jobs), error], error)
  for (const mine of [/ines/i, /okafor/i, /bikes/, /555/, /7788/, /204/, /Mark/, /Bell/]) assert.doesNotMatch(all, mine)
  assert.match(all, /logged \(warn\): Slow answer for …/)
  assert.match(all, /TypeError: … is not a function/)
})

test('a value that reads like code is still left out where a record has it', () => {
  // "broken" and "no customer" are in the code, but this sentence is somebody's note.
  const note = 'customer is broken on the job'
  const log = { ...at, at: 2, kind: 'log', level: 'log', text: `graphql: ${note}` } as Entry
  assert.match(text([call({}, { data: { note } }), log]), /logged \(log\): graphql: …$/)
})

test('a search for something is not a query', () => {
  const error = asked({ body: JSON.stringify({ query: 'Mark job' }), status: 500, bad: true })
  assert.doesNotMatch(text([error], error), /Mark/)
  assert.match(text([error], error), /sent: \{query: string\}/)
})

test('what somebody typed into a field is left out, also when it was never sent', () => {
  const field = new FakeElement('input')
  field.value = 'Mark'
  document.body.append(field)
  assert.doesNotMatch(text([{ ...at, at: 1, kind: 'log', level: 'log', text: 'job Mark' }]), /Mark/)
})

test('without the app’s words nearly everything is left out', () => {
  const error = boom("Cannot read properties of null (reading 'customer')")
  const all = [call({ q: 'x' }, jobs), error]
  const none = report(having(all), all, wordsOf([]), error).text
  assert.match(none, /Cannot read properties of null \(reading '…'\)/)
  assert.doesNotMatch(none, /Jobs|customer|graphql/)
})

test('says why a request failed', () => {
  const bad = (e: object) => of([asked({ bad: true, ...e })]).what
  assert.equal(bad({ status: undefined, failed: true }), '/graphql: no answer')
  assert.equal(bad({ status: 502 }), '/graphql: status 502')
  const error = call({ q: 'Ines' }, { errors: [{ message: 'Cannot read job for Ines', path: ['jobs', 3, 'customer'], extensions: { code: 'broken' } }] }, { bad: true })
  assert.equal(of([error]).what, 'Jobs: Cannot read job for …, broken, jobs.3.customer')
})

test('somebody named by the server’s error is left out of the error that the app makes of it too', () => {
  const api = call({}, { errors: [{ message: 'The job of Mark is broken' }] }, { bad: true })
  const error = boom('The job of Mark is broken')
  assert.doesNotMatch(text([api, error], error), /Mark/)
  assert.match(text([api, error], error), /job of … is broken/)
})

test('the same request again is the same by its name, not by what was asked for', () => {
  assert.ok(sameAs(rec, call({ q: 'a' }, 1), call({ q: 'b' }, 2)))
  assert.ok(!sameAs(rec, call({}, 1), asked({ body: '{"query":"query Other { jobs }"}' })))
})

test('a long story stays short, keeps the newest, and the error always', () => {
  const many = Array.from({ length: 400 }, (_, i): Entry => ({ ...at, at: i, kind: 'log', level: 'log', text: 'job '.repeat(500) }))
  const error = boom('x')
  const all = text([...many, error], error)
  assert.ok(all.length < 21_000)
  assert.match(all, /NOW, and this is what they ask about/)
  // Also when it's so long ago that the page has let go of it.
  assert.match(text(many, error), /NOW/)
  // The gate cuts off what's over its own limits, and the error comes last.
  const errors = Array.from({ length: 60 }, () => boom('… '.repeat(900), { parts: Array.from({ length: 8 }, () => ({ id: '4 JobRow', times: 1, props: '{…}'.repeat(900), state: ['…'] })) }))
  const most = text([...errors, error], error)
  assert.ok(Buffer.byteLength(most) < 24 * 1024 && most.split('\n').length < 200 && most.split('\n').every((l) => l.length < 1000))
})

test('takes time, but not much, on a large answer', () => {
  const big = { data: Array.from({ length: 20_000 }, (_, i) => ({ id: `J-${i}`, name: `Person ${i}` })) }
  const from = performance.now()
  text([call({}, big), boom('x')])
  assert.ok(performance.now() - from < 3000, `${performance.now() - from} ms`)
})

test('a name that is a word in the code stays here too, however it got on the page', () => {
  const log = (t: string): Entry => ({ ...at, at: 1400, kind: 'log', level: 'error', text: t })
  const get = (answer: unknown, url = 'http://app/search', more = {}) => asked({ method: 'GET', to: new URL(url), answer: typeof answer === 'string' ? answer : JSON.stringify(answer), ...more })
  // The control: without a record there is nothing to tell a name from a word.
  assert.match(text([log('error for Will')]), /error for Will/)
  for (const [name, all] of Object.entries({
    answer: [get({ name: 'Will Young' }), log('error for Will')],
    'small letters': [get({ name: 'Will Mark' }), log('link will-mark, will')],
    login: [get({ login: 'will', email: 'will.mark@x.test' }), log('error for will, will.mark')],
    'address of a request': [get({}, 'http://app/search?q=Will'), log('error for Will')],
    'an address in an error': [get({ errors: [{ message: 'No login for will.mark@x.test' }] }, undefined, { bad: true }), log('link mark')],
    'an address in a text': [get({ note: 'link to will.mark@x.test on the job' }), log('link will.mark@x.test')],
    'an address as a key': [get({ 'will.mark@x.test': 1 }), log('link will.mark@x.test')],
    'a path': [get({ login: 'will' }, 'http://app/link/will'), log('error')],
    'a path that says it in full': [get({}, 'http://app/note/Will%20Mark'), log('error for Will Mark')],
    'lines of JSON': [get('{"login":"will"}\n{"login":"mark"}'), log('link will, mark')],
    'a form': [asked({ sent: [{ note: 'Will' }] }), log('error for Will')],
    'an address as a body': [asked({ body: 'owner=Will&note=x' }), log('error for Will')],
    'an answer that is a page': [get('<p>Hello Will</p>'), log('error for Will')],
    'JSON in JSON': [get({ data: JSON.stringify({ owner: 'Will' }) }), log('error for Will')],
    'a long text': [get({ note: `Will ${'x '.repeat(1500)}` }), log('error for Will')],
    'keys': [get({ error: { Will: 3, Sandra: 2 } }), log('error')],
    'a text in a query': [asked({ body: JSON.stringify({ query: 'mutation { note(note: """call "Will" back""") { id } }' }) }), log('error for Will')],
    'first in an error of the server': [get({ errors: [{ message: 'Will is not valid' }] }, undefined, { bad: true }), boom('Will is not valid')],
    'an error of the server as text': [get({ errors: ['Will is not valid'] }, undefined, { bad: true }), boom('Will is not valid')],
    'the page’s address': [{ ...at, at: 1, kind: 'went', to: '/will' }, { ...at, at: 1, kind: 'went', to: '/link/will-mark' }],
  } as Record<string, Entry[]>)) {
    const { text, what } = of(all)
    assert.doesNotMatch(text + what, /\bwill\b|sandra|\bmark\b/i, `${name}: ${text}`)
  }
})

test('after a long day the newest still counts', () => {
  const rows = (n: number) => Array.from({ length: 300 }, (_, i) => ({ id: `J-${n}-${i}`, note: `Person ${n} ${i}` }))
  const all = [...Array.from({ length: 100 }, (_, n) => call({}, rows(n))), call({}, { note: 'customer is broken on the job', login: 'mark' }), { ...at, at: 1400, kind: 'log', level: 'log', text: 'note: customer is broken on the job, mark' } as Entry]
  assert.match(text(all), /: note: …$/)
})

test('zeros and the names of fields are shown', () => {
  const error = boom("Cannot read properties of null (reading 'daysLate')", { parts: [{ id: '4 JobRow', times: 1, props: '{job: {}}', state: ['0', '0', '0', '0'] }] })
  const all = [asked({ body: JSON.stringify({ sort: 'daysLate' }) }), error]
  assert.match(report(having(all), all, wordsOf(['daysLate job']), error).text, /reading 'daysLate'[^]*the state 0, 0, 0, 0$/)
})

test('where something couldn’t be looked at, words with a capital are left out, and the code’s own aren’t', () => {
  const all = [boom('Cannot read JobRow for Will')]
  const rec = { ...having(all), told: () => ({ ...tell([]), unsure: true }) } as Recorder
  assert.equal(report(rec, all, CODE, all[0]).what, 'TypeError: Cannot read JobRow for …')
})

test('amounts and dates are left out however they are written', () => {
  const log: Entry = { ...at, at: 1, kind: 'log', level: 'log', text: 'balance 12,450.75 on 3/4/85, $987,654.00, 1 234 567, and 12 jobs' }
  assert.doesNotMatch(text([log]), /450|3\/4|85|987|654|234/)
  assert.match(text([log]), /…, and 12 jobs|12 jobs/)
})

test('an error from any kind of server can be told', () => {
  const answer = (errors: unknown) => of([asked({ bad: true, status: 400, answer: JSON.stringify({ errors }) })]).what
  assert.equal(answer([{ type: 'field', msg: 'Invalid name', path: 'email' }]), '/graphql: Invalid name, email')
  for (const odd of [[null], [7], [{ message: { a: 1 }, path: [null] }], [{}], {}, 'x']) assert.match(answer(odd), /^\/graphql: /)
})

test('a search with many hashtags doesn’t hold up the page', () => {
  const from = performance.now()
  op(JSON.stringify({ query: '#a '.repeat(5000) }))
  op(JSON.stringify({ query: '#a\n'.repeat(5000) }))
  assert.ok(performance.now() - from < 500)
})
