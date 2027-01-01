// A stand-in for a company's sign-in page, by OpenID Connect. It does what a good one does, unless a test
// has it answer wrongly. Whoever opens its page is signed in as `user` at once, or after pressing a button.
import { createHash, createHmac, createSign, generateKeyPairSync, type KeyObject, randomUUID } from 'node:crypto'
import http from 'node:http'

export interface User {
  sub: string
  email?: string
  email_verified?: unknown
}
export interface Provider {
  issuer: string
  secret: string
  /** Who is signed in there now. Nobody if their account was closed. */
  user: User | undefined
  /** Shows a page with a button, as people see. */
  page: boolean
  /** What to change in the next answers: claims, the header, how it's signed, and what comes back with the code. */
  twist: { claims?: Record<string, unknown>; header?: Record<string, unknown>; sign?: 'other key' | 'secret' | 'none' | 'broken'; back?: Record<string, string | undefined>; reuse?: boolean; token?: { status: number; body: object } }
  about: Record<string, unknown>
  /** What the gate sent people here with, and what it asked for itself. */
  asked: URL[]
  swaps: { form: URLSearchParams; authorization?: string }[]
  /** How long it takes to answer the gate, in ms, and how much it was asked at once at most. */
  wait: number
  most: number
  /** More in its list of keys. */
  more: unknown[]
  /** A new key, under a name of its own or the old one's. */
  turnKeys(name?: string): void
  close(): void
}

const b64 = (v: string | Buffer) => Buffer.from(v).toString('base64url')
const newKey = (kid: string = randomUUID()) => ({ ...generateKeyPairSync('rsa', { modulusLength: 2048 }), kid })

/** `back` is the one address it sends people back to. */
export async function provider(back: string, port = 0): Promise<Provider> {
  let key = newKey()
  const other = newKey()
  const secret = 'a secret, with % and : in it'
  const codes = new Map<string, { nonce: string | null; challenge: string | null; user: User; used?: boolean }>()
  const token = (claims: object) => {
    const how = me.twist.sign
    const head = b64(JSON.stringify({ alg: how === 'secret' ? 'HS256' : how === 'none' ? 'none' : 'RS256', typ: 'JWT', kid: key.kid, ...me.twist.header }))
    const body = `${head}.${b64(JSON.stringify(claims))}`
    const rs = (k: KeyObject) => createSign('RSA-SHA256').update(body).sign(k)
    const signed = how === 'none' ? '' : how === 'secret' ? createHmac('sha256', secret).update(body).digest() : rs(how === 'other key' ? other.privateKey : key.privateKey)
    if (how === 'broken') return `${head}.${b64(JSON.stringify({ ...claims, sub: 'someone-else' }))}.${b64(signed)}`
    return `${body}.${b64(signed)}`
  }
  let now = 0
  const server = http.createServer(async (req, res) => {
    let text = ''
    for await (const c of req) text += c
    const url = new URL(req.url!, me.issuer)
    if (me.wait && url.pathname !== '/authorize') {
      me.most = Math.max(me.most, ++now)
      await new Promise((ok) => setTimeout(ok, me.wait))
      now--
    }
    const json = (v: object, status = 200) => res.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(v))
    if (url.pathname === '/.well-known/openid-configuration') return void json(me.about)
    if (url.pathname === '/keys') return void json({ keys: [...me.more, { ...key.publicKey.export({ format: 'jwk' }), kid: key.kid, use: 'sig', alg: 'RS256' }] })
    if (url.pathname === '/authorize') {
      const q = url.searchParams
      // A good provider only sends people to an address it was told of beforehand.
      if (q.get('redirect_uri') !== back || q.get('client_id') !== 'proteus' || q.get('response_type') !== 'code' || !q.get('scope')?.split(' ').includes('openid')) return void res.writeHead(400).end('not registered')
      if (me.page && !q.has('pressed')) {
        q.set('pressed', '1')
        return void res.writeHead(200, { 'content-type': 'text/html' }).end(`<!doctype html><html lang="en"><title>Acme</title><h1>Acme accounts</h1><a href="${url.pathname}?${q.toString().replaceAll('&', '&amp;')}">Continue as Ana</a>`)
      }
      me.asked.push(url)
      const to = new URL(back)
      const code = randomUUID()
      if (me.user) codes.set(code, { nonce: q.get('nonce'), challenge: q.get('code_challenge'), user: { ...me.user } })
      const answer = { ...(me.user ? { code } : { error: 'access_denied' }), state: q.get('state') ?? undefined, iss: me.issuer, ...me.twist.back }
      for (const [k, v] of Object.entries(answer)) if (v !== undefined) to.searchParams.set(k, v)
      return void res.writeHead(302, { location: to.href }).end()
    }
    if (url.pathname === '/token' && req.method === 'POST') {
      const form = new URLSearchParams(text)
      me.swaps.push({ form, authorization: req.headers.authorization })
      if (me.twist.token) return void json(me.twist.token.body, me.twist.token.status)
      const own = `Basic ${Buffer.from(`proteus:${encodeURIComponent(secret)}`).toString('base64')}`
      const post = form.get('client_id') === 'proteus' && form.get('client_secret') === secret
      if (req.headers.authorization !== own && !post) return void json({ error: 'invalid_client' }, 401)
      const c = codes.get(form.get('code') ?? '')
      const proof = createHash('sha256').update(form.get('code_verifier') ?? '').digest('base64url')
      if (!c || (c.used && !me.twist.reuse) || form.get('grant_type') !== 'authorization_code' || form.get('redirect_uri') !== back || c.challenge !== proof) return void json({ error: 'invalid_grant', error_description: 'That code is no good' }, 400)
      c.used = true
      const at = Math.floor(Date.now() / 1000)
      const claims = { iss: me.about.issuer, aud: 'proteus', iat: at, exp: at + 300, nonce: c.nonce, ...c.user, ...me.twist.claims }
      return void json({ access_token: 'an-access-token', token_type: 'Bearer', id_token: token(claims) })
    }
    res.writeHead(404).end()
  })
  await new Promise<void>((ok) => server.listen(port, '127.0.0.1', ok))
  const issuer = `http://127.0.0.1:${(server.address() as { port: number }).port}`
  const me: Provider = {
    issuer,
    secret,
    user: undefined,
    page: false,
    twist: {},
    wait: 0,
    most: 0,
    more: [],
    asked: [],
    swaps: [],
    about: { issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: `${issuer}/token`, jwks_uri: `${issuer}/keys`, authorization_response_iss_parameter_supported: true },
    turnKeys: (name) => void (key = newKey(name)),
    close: () => (server.closeAllConnections(), server.close()),
  }
  return me
}
