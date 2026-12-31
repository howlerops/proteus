import type { Edit, Inspect, Runtime, State, Transport } from './types.ts'

/** Carries a sentence that is fine to show as it is. */
export class Said extends Error {}

const base = new URL('.', import.meta.url).pathname

async function ask<T>(path: string, body?: unknown): Promise<T> {
  let res: Response
  try {
    res = await fetch(`${base}api/${path}`, body === undefined ? {} : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })
  } catch {
    throw new Said('You seem to be offline. Nothing changed.')
  }
  const answer = (await res.json().catch(() => ({}))) as T & { error?: string }
  if (!res.ok) throw new Said(answer.error ?? 'Something went wrong, and nothing changed. Try again.')
  return answer
}

export const http = (runtime: Runtime): Transport => ({
  state: () => ask<State>('state'),
  inspect: (marks, texts) => ask<Inspect>('inspect', { marks, texts }),
  change: (edit: Edit, route, version) => ask('change', { edit, route, version }),
  undo: async (id) => (await ask<{ state: State }>('undo', { id })).state,
  keep: async (id) => (await ask<{ state: State }>('keep', { id })).state,
  patch: (without) =>
    // A script from our own address works under a strict content policy, where evaluating text would not.
    new Promise((ok, fail) => {
      const s = document.createElement('script')
      const q = new URLSearchParams({ have: JSON.stringify(runtime.have()) })
      if (without !== undefined) q.set('without', String(without))
      s.src = `${base}patch.js?${q}`
      s.onload = () => (s.remove(), ok())
      s.onerror = () => (s.remove(), fail(new Said("The page couldn't be updated. Reload and try again.")))
      document.head.append(s)
    }),
})
