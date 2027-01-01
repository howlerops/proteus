import type { Edit, Inspect, Runtime, State, Transport } from './types.ts'

/** Carries a sentence that is fine to show as it is. */
export class Said extends Error {}
/** Signed out, or no longer on the list. The gate then answers as it would to anyone. */
export class Gone extends Error {}

const base = new URL('.', import.meta.url).pathname
const sleep = (ms: number) => new Promise((ok) => setTimeout(ok, ms))

export function http(runtime: Runtime): Transport {
  // Always a POST, so nothing between here and the gate keeps an answer.
  const post = (path: string, body: object) =>
    fetch(`${base}api/${path}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ ...body, build: runtime.build() }) })

  const ask = async <T>(path: string, body: object = {}): Promise<T> => {
    let res: Response
    try {
      res = await post(path, body)
    } catch {
      throw new Said('You seem to be offline. Nothing changed.')
    }
    if (res.status === 404) throw new Gone('Sign in again to keep editing.')
    const answer = (await res.json().catch(() => ({}))) as T & { error?: string }
    if (!res.ok) throw new Said(answer.error ?? 'Something went wrong, and nothing changed. Try again.')
    return answer
  }

  return {
    state: async (watch) => (await ask<{ state: State }>(watch ? 'state?watch' : 'state')).state,
    inspect: (marks, texts) => ask<Inspect>('inspect', { marks, texts }),
    change: (edit: Edit, route, version, label) => ask('change', { edit, route, version, label }),
    undo: async (id) => (await ask<{ state: State }>('undo', { id })).state,
    keep: async (id) => (await ask<{ state: State }>('keep', { id })).state,
    back: async (id) => (await ask<{ state: State }>('back', { id })).state,
    ask: async (text, route, marks, seen, more) => (await ask<{ state: State }>('ask', { text, route, marks, seen, ...more })).state,
    report: async (text, route, report) => (await ask<{ text: string }>('report', { text, route, report })).text,
    accept: async (id) => (await ask<{ state: State }>('accept', { id })).state,
    drop: async (id) => (await ask<{ state: State }>('drop', { id })).state,
    look: (id) => `${base}look/${id}`,
    patch: (without) =>
      // A script from our own address works under a strict content policy, where evaluating text would not.
      new Promise((ok, fail) => {
        const s = document.createElement('script')
        const q = new URLSearchParams({ have: JSON.stringify(runtime.have()) })
        if (without !== undefined) q.set('without', String(without))
        s.src = `${base}patch.js?${q}`
        s.onload = () => (s.remove(), ok())
        s.onerror = () => (s.remove(), fail(new Said("This page couldn't be updated. Reload it to see your changes. They're safe.")))
        document.head.append(s)
      }),
    gone: async () => {
      for (let wait = 0; ; ) {
        if (document.hidden) await new Promise((ok) => document.addEventListener('visibilitychange', ok, { once: true }))
        const status = await post('alive', {}).then((r) => r.status, () => 0)
        if (status === 404) return
        // It answers after a while if all is well. Anything else is a gate that's away for a moment.
        wait = status === 204 ? 0 : Math.min(30_000, wait * 2 + 1000)
        await sleep(wait)
      }
    },
  }
}
