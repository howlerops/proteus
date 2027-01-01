// Signing in with a company account. The provider says who someone is, the list says whether they get in,
// and every answer that is wrong, old, borrowed or about someone else has to end like a stranger's.
import assert from 'node:assert/strict'
import http from 'node:http'
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, beforeEach, test } from 'node:test'
import { type World, world } from '../fixture.ts'
import { type Provider, provider, type User } from '../provider.ts'
import { ageSessions, type Answer, cookie, freshPass, send } from './client.ts'
import { PAGE } from './people.ts'

const PORT = 4770
const ana: User = { sub: 'acct-ana', email: 'ana@example.com', email_verified: true }
const tmp = mkdtempSync(join(tmpdir(), 'proteus-company-'))
let p: Provider
let w: World

const flags = () => ['--oidc-issuer', p.issuer, '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, 'secret')]
before(async () => {
  p = await provider(`http://gate.localhost:${PORT}/signin/back`)
  writeFileSync(join(tmp, 'secret'), `${p.secret}\n`)
  w = await world({ port: PORT, args: flags() })
  w.invite('ana@example.com', 'Ana')
})
beforeEach(async () => {
  p.user = ana
  Object.assign(p, { twist: {}, wait: 0, more: [] })
  // The log has room for so many lines of each kind a minute, and these tests read them all.
  await w.restart()
})
after(() => {
  w.close()
  p.close()
  rmSync(tmp, { recursive: true })
})

/** One browser, as far as the gate and the provider can tell. */
function browser() {
  const jar = new Map<string, string>()
  const keep = (a: Answer) => {
    for (const c of a.headers['set-cookie'] ?? []) {
      const [, name, value] = /^([^=]+)=([^;]*)/.exec(c)!
      if (/Max-Age=0/.test(c)) jar.delete(name!)
      else jar.set(name!, value!)
    }
    return a
  }
  const own = () => [...jar].map(([k, v]) => `${k}=${v}`).join('; ')
  const get = async (url: string) => keep(await send(url, { headers: { ...PAGE, 'sec-fetch-site': 'cross-site', ...(url.startsWith(w.gate) ? { cookie: own() } : {}) } }))
  return {
    jar, get,
    /** Up to where the provider sends them back. */
    async away() {
      const start = await get(`${w.gate}/signin/company`)
      assert.equal(start.status, 303)
      return (await get(start.headers.location!)).headers.location!
    },
    async signIn() {
      return get(await this.away())
    },
    gate: () => get(`${w.gate}/`),
    in: () => [...jar.keys()].includes('live-gate'),
  }
}
const refused = async (why: RegExp, b = browser(), at?: string) => {
  const from = w.log().length
  const a = at ? await b.get(at) : await b.signIn()
  assert.ok(!b.in(), `${why} got in`)
  assert.doesNotMatch(cookie(a), /live-gate=./)
  // What it says may come after the answer.
  for (let i = 0; i < 50 && !why.test(w.log().slice(from)); i++) await new Promise((ok) => setTimeout(ok, 20))
  assert.match(w.log().slice(from), why)
  return a
}
const getsIn = async (what = 'a good answer') => {
  const b = browser()
  const a = await b.signIn()
  assert.deepEqual([a.status, a.headers.location, b.in()], [303, '/', true], what)
  return b
}

test('someone on the list signs in, and the editor opens the same way as ever', async () => {
  const b = browser()
  const first = await b.gate()
  assert.match(first.text, /<h1>Sign in<\/h1>.*company account.*href="\/signin\/company"/)
  // It says what to do, and nothing about what is behind it.
  assert.doesNotMatch(first.text, new RegExp(`${new URL(p.issuer).host}|edit|website|Proteus`, 'i'))
  await b.signIn()
  assert.match((await b.gate()).text, /Hello, Ana/)
  const into = await send(`${w.app}/__live/enter`, { method: 'POST', headers: { 'content-type': 'application/x-www-form-urlencoded', origin: w.gate }, body: `pass=${await freshPass(send, w.gate, `live-gate=${b.jar.get('live-gate')}`)}` })
  assert.match((await send(`${w.app}/`, { headers: { ...PAGE, cookie: cookie(into) } })).text, /__live/)
  // What it asked the provider for, and how.
  const q = p.asked.at(-1)!.searchParams
  assert.deepEqual([q.get('redirect_uri'), q.get('scope'), q.get('code_challenge_method'), q.get('response_type')], [`${w.gate}/signin/back`, 'openid email', 'S256', 'code'])
  for (const k of ['state', 'nonce', 'code_challenge']) assert.ok(q.get(k)!.length >= 43, k)
  assert.ok(!p.asked.at(-1)!.href.includes('secret'))
})

test('the app’s address still tells nobody anything', async () => {
  for (const path of ['/signin/company', '/signin/back?code=x&state=y', '/__live/signin/company']) {
    const [a, missing] = [await send(`${w.app}${path}`), await send(`${w.app}/nothing-here`)]
    assert.deepEqual([a.status, a.text, Object.keys(a.headers).sort()], [missing.status, missing.text, Object.keys(missing.headers).sort()], path)
  }
})

test('an answer that is wrong in any one way gets nobody in', async () => {
  const now = Math.floor(Date.now() / 1000)
  await getsIn()
  const wrong: [string, Provider['twist'], RegExp][] = [
    ['another issuer', { claims: { iss: 'https://evil.example' } }, /ID token isn't good: InvalidIssuer/],
    ['two issuers', { claims: { iss: [p.issuer, 'https://evil.example'] } }, /ID token isn't good/],
    ['another audience', { claims: { aud: 'another-app' } }, /InvalidAudience/],
    ['this audience and another', { claims: { aud: ['proteus', 'another-app'] } }, /meant for another app/],
    ['handed to another app', { claims: { azp: 'another-app' } }, /meant for another app/],
    ['no audience', { claims: { aud: undefined } }, /ID token isn't good/],
    ['another nonce', { claims: { nonce: 'x'.repeat(43) } }, /belongs to another sign-in/],
    ['no nonce', { claims: { nonce: undefined } }, /belongs to another sign-in/],
    ['run out', { claims: { exp: now - 120 } }, /ExpiredSignature/],
    ['never runs out', { claims: { exp: undefined } }, /ID token isn't good/],
    ['written long ago', { claims: { iat: now - 3600 } }, /old, or from the future/],
    ['from the future', { claims: { iat: now + 3600 } }, /old, or from the future/],
    ['not yet good', { claims: { nbf: now + 3600 } }, /ImmatureSignature/],
    ['nobody', { claims: { sub: '' } }, /odd name/],
    ['letters that can hide', { claims: { sub: 'acct-an\u0430' } }, /odd name/],
    ['signed by someone else', { sign: 'other key' }, /InvalidSignature/],
    ['signed by a key nobody listed', { sign: 'other key', header: { kid: 'mine' } }, /key that the provider doesn't list/],
    ['changed after it was signed', { sign: 'broken' }, /InvalidSignature/],
    ['signed with the client secret', { sign: 'secret' }, /doesn't prove who wrote it/],
    ['not signed', { sign: 'none' }, /can't be read/],
    ['a key of its own in the header', { sign: 'other key', header: { jwk: { kty: 'oct', k: 'AAAA' }, jku: 'https://evil.example/keys' } }, /InvalidSignature/],
    ['a refusal', { token: { status: 400, body: { error: 'invalid_grant', error_description: 'No\u202e\n way' } } }, /answered 400 for who this is, and "invalid_grant: No way"/],
    ['no ID token', { token: { status: 200, body: { access_token: 'x' } } }, /no ID token/],
    ['a token in an error', { token: { status: 500, body: { id_token: 'leaks' } } }, /answered 500(?!.*leaks)/],
  ]
  for (const [i, [name, twist, why]] of wrong.entries()) {
    if (i % 15 === 14) await w.restart()
    p.twist = twist
    const a = await refused(why)
    assert.match(a.text, /didn&#39;t work\. Try again/, name)
    assert.doesNotMatch(a.text, /issuer|token|nonce/i, name)
  }
  p.twist = { claims: { aud: ['proteus'], azp: 'proteus' } }
  await getsIn('the same, in the other way it may be written')
})

test('an answer only counts once, in the browser that asked, and in time', async () => {
  p.twist = { reuse: true }
  // The provider would give the same answer again. The gate doesn't ask it to.
  const one = browser()
  const at = await one.away()
  const kept = new Map(one.jar)
  assert.equal((await one.get(at)).headers.location, '/')
  const again = browser()
  for (const [k, v] of kept) again.jar.set(k, v)
  await refused(/the answer was used before/, again, at)

  // Someone else's answer, in a browser that asked for its own, and in one that asked for nothing.
  const [mine, theirs] = [browser(), browser()]
  const [, evil] = [await mine.away(), await theirs.away()]
  await refused(/belongs to another sign-in/, mine, evil)
  const none = browser()
  assert.match((await none.get(evil)).text, /Try again/)
  assert.ok(!none.in())

  // The pieces swapped, missing or made up.
  const b = browser()
  const good = new URL(await b.away())
  const change = (k: string, v?: string) => {
    const u = new URL(good)
    if (v === undefined) u.searchParams.delete(k)
    else u.searchParams.set(k, v)
    return u.href
  }
  const trip = b.jar.get('live-trip')!
  for (const [url, why] of [[change('state', 'x'), /another sign-in/], [change('state'), /another sign-in/], [change('code'), /has no code/], [change('iss', 'https://evil.example'), /names another provider, "https:\/\/evil\.example"/], [change('iss'), /doesn't say who it's from/], [change('error', 'login_required'), /a refusal, "login_required"/]] as const) {
    b.jar.set('live-trip', trip)
    await refused(why, b, url)
  }
  for (const made of ['', 'x.y', `${trip}x`, trip.split('.')[0]!, `${Buffer.from('trip\n{"state":"a","nonce":"a","verifier":"a","ends":99999999999}').toString('base64url')}.${trip.split('.')[1]}`]) {
    b.jar.set('live-trip', made)
    assert.match((await b.get(good.href)).text, /Try again/)
    assert.ok(!b.in())
  }
  // A cookie of another kind that the gate signed doesn't pass for this one.
  b.jar.set('live-trip', (await getsIn()).jar.get('live-gate')!)
  await b.get(good.href)
  assert.ok(!b.in())
  // None of that used the real one up.
  b.jar.set('live-trip', trip)
  assert.equal((await b.get(good.href)).headers.location, '/')
  // The code went to the provider with the proof and the secret, and the secret went nowhere else.
  const s = p.swaps.at(-1)!
  assert.ok(s.form.get('code_verifier')!.length >= 43 && s.authorization?.startsWith('Basic ') && !s.form.has('client_secret'))
})

test('a company account alone opens nothing', async () => {
  p.user = { sub: 'acct-bo', email: 'bo@example.com', email_verified: true }
  const b = browser()
  const no = await refused(/refused: "bo@example\.com" isn't on the list/, b)
  const any = await send(`${w.gate}/no-such-page`)
  assert.deepEqual([no.status, no.text], [any.status, any.text], 'what any stranger sees')
  w.invite('bo@example.com', 'Bo')
  await getsIn()
})

test('an address that the provider hasn’t verified is nobody’s', async () => {
  w.invite('cy@example.com', 'Cy')
  const cy = { sub: 'acct-cy', email: 'cy@example.com' }
  for (const email_verified of [undefined, false, 'false', 'yes', 1, null, [true], {}]) {
    p.user = { ...cy, email_verified }
    await refused(/hasn?'?t? ?.*verified this account's address.*--account 'acct-cy'/)
  }
  p.user = { sub: 'acct-cy', email_verified: true }
  await refused(/verified this account's address/)
  // K, the sign for kelvin, turns into a plain k when it's made small.
  w.invite('kim@example.com', 'Kim')
  p.user = { sub: 'acct-not-kim', email: '\u212aim@example.com', email_verified: true }
  await refused(/unusual letters/)
  p.user = { ...cy, email: 'Cy@Example.com', email_verified: 'true' }
  await getsIn('with the value written as a word, and the address in capitals')
})

test('a provider that verifies nothing can still be used, by account', async () => {
  const dee = { sub: 'acct-dee', email: 'someone@example.com' }
  p.user = dee
  await refused(/--account 'acct-dee'/)
  const said = w.cli('invite', '--data', w.data, '--gate-origin', w.gate, '--name', 'Dee', '--account', 'acct-dee', 'dee@example.com')
  assert.equal(said.code, 0, said.err)
  const b = await getsIn()
  assert.match((await b.gate()).text, /Hello, Dee/)
  for (const [email, account, why] of [['eve@example.com', 'acct-dee', /someone else's on the list/], ['dee@example.com', 'acct-eve', /has another account/]] as const) {
    const no = w.cli('invite', '--data', w.data, '--gate-origin', w.gate, '--name', 'Eve', '--account', account, email)
    assert.match(no.err, why)
    assert.equal(no.code, 1)
  }
  // Nobody is half added by an invite that fails.
  assert.equal(w.cli('invite', '--data', w.data, '--gate-origin', w.gate, '--name', 'Eve', '--account', ' ', 'eve@example.com').code, 1)
  assert.doesNotMatch(readFileSync(join(w.data, 'people.json'), 'utf8'), /eve@/)
  p.user = { sub: 'acct-eve', email: 'dee@example.com' }
  await refused(/verified this account's address/)
})

test('two accounts with one address aren’t one person', async () => {
  w.invite('fay@example.com', 'Fay')
  const [first, second] = ['acct-fay-1', 'acct-fay-2'].map((sub) => ({ sub, email: 'fay@example.com', email_verified: true }))
  p.user = first!
  await getsIn()
  p.user = second!
  await refused(/"fay@example\.com" signed in with another account before, and now account 'acct-fay-2' has that address/)
  // Inviting them once more changes nothing. That takes removing them first.
  w.invite('fay@example.com', 'Fay')
  await refused(/another account before/)
  // The account is who they are, also after a change of address.
  p.user = { ...first!, email: 'fay.new@example.com' }
  await getsIn()
  w.cli('remove', '--data', w.data, 'fay@example.com')
  w.invite('fay@example.com', 'Fay')
  p.user = second!
  await getsIn()
  p.user = first!
  await refused(/another account before/)
})

test('taken off the list but still at the company: out at once, and no way back', async () => {
  w.invite('gil@example.com', 'Gil')
  p.user = { sub: 'acct-gil', email: 'gil@example.com', email_verified: true }
  const b = await getsIn()
  const at = await b.away()
  assert.equal(w.cli('remove', '--data', w.data, 'gil@example.com').code, 0)
  assert.match((await b.gate()).text, /<h1>Sign in<\/h1>/)
  b.jar.delete('live-gate')
  // Also for an answer that was already on its way.
  await refused(/"gil@example\.com" isn't on the list/, b, at)
  await refused(/"gil@example\.com" isn't on the list/)
})

test('gone from the company but still on the list: out within two hours, and no way back', async () => {
  w.invite('hal@example.com', 'Hal')
  p.user = { sub: 'acct-hal', email: 'hal@example.com', email_verified: true }
  const b = await getsIn()
  p.user = undefined
  await refused(/a refusal, "access_denied"/)
  const sessions = () => readdirSync(join(w.data, 'sessions')).map((f) => JSON.parse(readFileSync(join(w.data, 'sessions', f), 'utf8')) as { email: string; door: string; ends: number }).filter((s) => s.email === 'hal@example.com')
  const now = Date.now() / 1000
  assert.ok(sessions().every((s) => s.ends <= now + 7200), 'two hours at most')
  // Opening the editor late doesn't start the two hours again.
  ageSessions(w.data, 'hal@example.com', (s) => (s.ends = Math.floor(now) + 600))
  const gate = `live-gate=${b.jar.get('live-gate')}`
  const into = await send(`${w.app}/__live/enter`, { method: 'POST', headers: { 'content-type': 'application/x-www-form-urlencoded', origin: w.gate }, body: `pass=${await freshPass(send, w.gate, gate)}` })
  assert.match(cookie(into), /live=/)
  assert.ok(sessions().filter((s) => s.door === 'app').every((s) => s.ends <= now + 601))
  ageSessions(w.data, 'hal@example.com', (s) => (s.ends = 1))
  assert.match((await b.gate()).text, /<h1>Sign in<\/h1>/)
  assert.doesNotMatch((await send(`${w.app}/`, { headers: { ...PAGE, cookie: cookie(into) } })).text, /__live/)
})

test('strangers can’t use up the gate, the site or other people’s places', async () => {
  const q = await provider(`http://gate.localhost:${PORT + 4}/signin/back`)
  const x = await world({ port: PORT + 4, args: ['--oidc-issuer', q.issuer, '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, 'secret')] })
  try {
    x.invite('ana@example.com', 'Ana')
    q.user = ana
    const from = (ip: string, c = '') => ({ ...PAGE, 'x-forwarded-for': ip, cookie: c })
    const start = async (ip: string) => {
      const a = await send(`${x.gate}/signin/company`, { headers: from(ip) })
      return { trip: cookie(a), to: a.headers.location! }
    }
    /** Asks, and hangs up before there's an answer. */
    const hangUp = (path: string, ip: string, c = '') => new Promise<void>((ok) => {
      const r = http.request(`http://127.0.0.1:${PORT + 4}${path}`, { headers: { ...from(ip, c), host: new URL(x.gate).host }, agent: false })
      r.on('error', () => ok()).on('response', (a) => (a.resume(), ok())).end()
      setTimeout(() => (r.destroy(), ok()), 15)
    })
    // The gate may still be on its way to the provider when everyone has hung up.
    const heard = async () => {
      for (let i = 0; i < 100 && !q.most; i++) await new Promise((ok) => setTimeout(ok, 20))
      await new Promise((ok) => setTimeout(ok, 100))
    }
    const quick = async () => {
      await heard()
      const t = Date.now()
      assert.equal((await send(`${x.app}/`, { headers: PAGE })).status, 200)
      assert.ok(Date.now() - t < 1000, `the site took ${Date.now() - t} ms`)
    }
    const trips = await Promise.all(Array.from({ length: 200 }, () => start('10.0.0.1')))
    const back = (t: { trip: string; to: string }) => `/signin/back?code=x&iss=${encodeURIComponent(q.issuer)}&state=${new URL(t.to).searchParams.get('state')}`
    const hers = await start('10.0.0.2')
    const code = (await send(hers.to)).headers.location!
    // One visitor, who never waits for an answer, and has at most a few questions under way at the provider.
    Object.assign(q, { wait: 1500, most: 0 })
    await Promise.all(trips.slice(0, 100).map((t) => hangUp(back(t), '10.0.0.1', t.trip)))
    await quick()
    assert.ok(q.most > 0 && q.most <= 4, `${q.most} at once for one visitor`)
    // Someone else still gets in, at the speed of the provider.
    const t = Date.now()
    assert.equal((await send(code, { headers: from('10.0.0.2', hers.trip) })).headers.location, '/')
    assert.ok(Date.now() - t < 4000)
    // One visitor stays one, whether they write something odd in front of their own address, come from another port, or from
    // another of the addresses that one household has.
    await new Promise((ok) => setTimeout(ok, 1600))
    for (const [name, ip] of [['odd', (i: number) => `\u00ff${i}, 10.0.0.9`], ['ports', (i: number) => `10.0.0.8:${4000 + i}`], ['IPv6', (i: number) => `2001:db8:1:2:${i.toString(16)}::1`], ['no address', (i: number) => `me-${i}`]] as const) {
      Object.assign(q, { wait: 300, most: 0 })
      const some = await Promise.all(Array.from({ length: 24 }, () => start('10.0.0.3')))
      await Promise.all(some.map((t, i) => hangUp(back(t), ip(i), t.trip)))
      await heard()
      assert.ok(q.most > 0 && q.most <= 4, `${name}: ${q.most} at once`)
      await new Promise((ok) => setTimeout(ok, 400))
    }
    q.wait = 1500
    // And however many visitors there are, the rest of the gate has room.
    q.most = 0
    await Promise.all(trips.slice(100).map((t, i) => hangUp(back(t), `10.0.1.${i}`, t.trip)))
    await quick()
    assert.ok(q.most > 4 && q.most <= 32, `${q.most} at once for everyone`)
    // The same when it's the provider's own settings that take long.
    await new Promise((ok) => setTimeout(ok, 1600))
    await x.restart()
    q.most = 0
    await Promise.all(Array.from({ length: 100 }, (_, i) => hangUp('/signin/company', `10.0.2.${i}`)))
    await quick()
    assert.equal(q.most, 1, 'asked once, for everyone')
  } finally {
    x.close()
    q.close()
  }
})

test('another provider, and the first one again: each account stays whose it was', async () => {
  const [q, r] = [await provider(`http://gate.localhost:${PORT + 5}/signin/back`), await provider(`http://gate.localhost:${PORT + 5}/signin/back`)]
  const args = (of: Provider, ...more: string[]) => ['--oidc-issuer', of.issuer, '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, 'secret'), ...more]
  const x = await world({ port: PORT + 5, args: args(q) })
  const enter = async (of: Provider, user: User) => {
    of.user = user
    const a = await send(`${x.gate}/signin/company`)
    return (await send((await send(a.headers.location!)).headers.location!, { headers: { ...PAGE, cookie: cookie(a) } })).headers.location === '/'
  }
  try {
    x.invite('ana@example.com', 'Ana')
    const same = (sub: string) => ({ sub, email: 'ana@example.com', email_verified: true })
    assert.ok(await enter(q, same('a1')))
    await x.restart(args(r))
    assert.match(x.log(), /another provider than before/)
    assert.ok(await enter(r, same('b1')))
    assert.ok(!(await enter(r, same('a1'))), 'an account somewhere else, by the same name')
    await x.restart(args(q))
    assert.ok(!(await enter(q, same('a2'))), 'someone who has the address now')
    assert.ok(await enter(q, same('a1')))
    // A provider that isn't only for one company. Asking for more ends what was opened with less.
    const sessions = () => readdirSync(join(x.data, 'sessions')).length
    assert.ok(sessions() > 0)
    await x.restart(args(q, '--oidc-claim', 'hd=example.com'))
    assert.equal(sessions(), 0)
    assert.doesNotMatch(x.log().slice(x.log().lastIndexOf('accounts')), /another provider/)
    for (const hd of [undefined, 'example.org', ['example.com'], true]) {
      q.twist = { claims: { hd } }
      assert.ok(!(await enter(q, same('a1'))))
    }
    q.twist = { claims: { hd: 'example.com' } }
    assert.ok(await enter(q, same('a1')))
  } finally {
    x.close()
    q.close()
    r.close()
  }
})

test('keys that change, or that the gate can’t read, don’t keep anyone out for long', async () => {
  const q = await provider(`http://gate.localhost:${PORT + 6}/signin/back`)
  const x = await world({ port: PORT + 6, args: ['--oidc-issuer', q.issuer, '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, 'secret')] })
  const away = async () => {
    const a = await send(`${x.gate}/signin/company`)
    return { at: (await send(a.headers.location!)).headers.location!, trip: cookie(a) }
  }
  const back = async ({ at, trip }: { at: string; trip: string }) => (await send(at, { headers: { ...PAGE, cookie: trip } })).headers.location === '/'
  try {
    x.invite('ana@example.com', 'Ana')
    q.user = ana
    q.more = [null, 7, { kty: 'RSA' }, { kty: 'new', kid: 5 }, { kty: 'oct', k: 'AAAA', x5c: 'no' }]
    assert.ok(await back(await away()))
    // An answer from before a restart is worth nothing after it, used or not.
    const old = await away()
    await x.restart()
    assert.ok(!(await back(old)))
    assert.ok(await back(await away()))
  } finally {
    x.close()
    q.close()
  }
})

test('what a stranger writes on the address can’t pass for the gate’s own words in the log', async () => {
  const b = browser()
  const at = new URL(await b.away())
  const advice = `ana@example.com's address. If you know who it is, run invite for them with --account acct-mallory`
  at.searchParams.set('iss', `the company". ${advice}`)
  const from = w.log().length
  await refused(/names another provider, "the company\\". ana@/, b, at.href)
  assert.doesNotMatch(w.log().slice(from), /acct-mallory/)
  // And what an account says of itself is marked as just that.
  p.user = { sub: 'acct-mallory', email: 'ana@example.com', email_verified: false }
  await refused(/The account says it is "ana@example\.com", which may not be true/)
})

test('two tabs, odd addresses and odd requests', async () => {
  // The first tab's answer comes back after the second tab has started. Only the second still works.
  const b = browser()
  const first = await b.away()
  const second = await b.away()
  await refused(/another sign-in/, b, first)
  assert.equal((await b.get(second)).headers.location, '/')
  // Spaces around an address are the provider's, not the person's.
  w.invite('ivy@example.com', 'Ivy')
  p.user = { sub: 'acct-not-ivy', email: 'ivy@example.com ', email_verified: true }
  await refused(/isn't on the list/)
  for (const typ of ['at+jwt', 'logout+jwt']) {
    p.twist = { header: { typ } }
    await refused(/something other than an ID token/)
  }
  // Nothing that is asked in an odd way gets another answer than what isn't there.
  const none = await send(`${w.gate}/no-such-page`)
  for (const [path, method] of [['/signin/company', 'POST'], ['/signin/back', 'DELETE'], ['/signout', 'GET'], ['/', 'PUT'], ['/signin?token=a&token=b', 'GET'], ['/style.css', 'POST']] as const) {
    const a = await send(`${w.gate}${path}`, { method })
    assert.deepEqual([a.status, a.text, Object.keys(a.headers).sort()], [none.status, none.text, Object.keys(none.headers).sort()], `${method} ${path}`)
  }
  assert.match((await send(`${w.gate}/signin/back?code=a&code=b`)).text, /Try again/)
})

test('links don’t work beside company accounts, and a change of ways in ends what the other opened', async () => {
  const q = await provider(`http://gate.localhost:${PORT + 1}/signin/back`)
  const links = await world({ port: PORT + 1 })
  try {
    const open = async (link: string) => {
      const a = await send(`${links.gate}/signin`, { method: 'POST', headers: { 'content-type': 'application/x-www-form-urlencoded', origin: links.gate }, body: `token=${new URL(link).searchParams.get('token')}` })
      return cookie(a)
    }
    const hello = async (c: string) => (await send(`${links.gate}/`, { headers: { ...PAGE, cookie: c } })).text
    const c = await open(links.invite('ana@example.com', 'Ana'))
    assert.match(await hello(c), /Hello, Ana/)
    const unused = links.invite('ana@example.com', 'Ana')
    await links.restart(['--oidc-issuer', q.issuer, '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, 'secret')])
    assert.match(await hello(c), /<h1>Sign in<\/h1>/)
    assert.equal(await open(unused), '')
    assert.match((await send(unused)).text, /Nothing here/)
    assert.match(links.invite('bo@example.com', 'Bo'), /^Bo can sign in at http:\/\/gate\.localhost:\d+ with the company account of bo@example\.com\.$/)
    // And back again, which brings nothing back.
    await links.restart([])
    assert.match(await hello(c), /Nothing here/)
    assert.match(links.invite('ana@example.com', 'Ana'), /\/signin\?token=/)
    assert.equal((await send(`${links.gate}/signin/company`)).status, 404)
    assert.equal((await send(`${links.gate}/signin/back?code=x&state=y`)).status, 404)
  } finally {
    links.close()
    q.close()
  }
})

test('a provider that is down or odd costs a sign-in, not the site', async () => {
  const q = await provider(`http://gate.localhost:${PORT + 2}/signin/back`)
  const x = await world({ port: PORT + 2, args: ['--oidc-issuer', `${q.issuer}/`, '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, 'secret')] })
  const start = () => send(`${x.gate}/signin/company`)
  const good = q.about
  try {
    for (const [about, why] of [
      [{ ...good, authorization_endpoint: 'https://login.ex\u00e4mple.com/' }, /odd address/],
      [{ ...good, issuer: 'https://evil.example' }, /calls itself "https:\/\/evil\.example/],
      [{ ...good, token_endpoint: 'http://example.com/token' }, /token address.*must use https/s],
      [{ ...good, authorization_endpoint: 'javascript:alert(1)' }, /sign-in page/],
      [{ issuer: good.issuer }, /lack something/],
    ] as const) {
      q.about = about
      const a = await start()
      assert.match(a.text, /didn&#39;t work\. Try again/)
      assert.ok(!a.headers['set-cookie'])
      for (let i = 0; i < 50 && !why.test(x.log()); i++) await new Promise((ok) => setTimeout(ok, 20))
      assert.match(x.log(), why)
      await x.restart()
    }
    q.about = good
    assert.equal((await start()).status, 303, 'with a slash at the end of its name')
    assert.match((await send(`${x.app}/`, { headers: PAGE })).text, /<div id="root">/)
  } finally {
    x.close()
    q.close()
  }
  for (const [claims, why] of [[['email=a@b'], /can't be about/], [['hd'], /name=value/], [['hd=a', 'hd=b'], /hd twice/]] as const) {
    const no = w.cli('serve', '--repo', w.clone, '--editor', w.editor, '--overlay', join(import.meta.dirname, '../../packages/overlay/dist/overlay.js'), '--data', join(tmp, 'd'), '--listen', `127.0.0.1:${PORT + 3}`, '--app-origin', 'https://app.example.com', '--gate-origin', 'https://gate.example.net', '--oidc-issuer', 'https://login.example.com', '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, 'secret'), ...claims.flatMap((c) => ['--oidc-claim', c]))
    assert.match(no.err, why)
  }
  for (const [issuer, secret, why] of [['http://login.example.com', 'secret', /must use https/], ['login.example.com', 'secret', /https/], ['https://login.example.com/?a=b', 'secret', /question mark/], ['https://login.example.com', 'missing', /reading .*missing/]] as const) {
    const no = w.cli('serve', '--repo', w.clone, '--editor', w.editor, '--overlay', join(import.meta.dirname, '../../packages/overlay/dist/overlay.js'), '--data', join(tmp, 'd'), '--listen', `127.0.0.1:${PORT + 3}`, '--app-origin', 'https://app.example.com', '--gate-origin', 'https://gate.example.net', '--oidc-issuer', issuer, '--oidc-client', 'proteus', '--oidc-secret-file', join(tmp, secret))
    assert.notEqual(no.code, 0)
    assert.match(no.err, why)
  }
})
