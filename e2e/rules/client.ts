import http from 'node:http'

export interface Answer {
  status: number
  headers: http.IncomingHttpHeaders
  text: string
}
export type Send = (url: string, init?: { method?: string; headers?: Record<string, string>; body?: string; via?: number }) => Promise<Answer>

/** Speaks HTTP with nothing added or tidied: no cookie jar, no path clean-up, any header. */
export const send: Send = (url, init = {}) => {
  const [, host, path] = /^http:\/\/([^/]+)(.*)$/s.exec(url)!
  return new Promise((ok, fail) => {
    const req = http.request(
      { host: '127.0.0.1', port: init.via ?? Number(host!.split(':')[1]), path: path || '/', method: init.method ?? 'GET', headers: { host: host!, ...init.headers }, agent: false },
      async (res) => {
        let text = ''
        for await (const c of res) text += c
        ok({ status: res.statusCode!, headers: res.headers, text })
      },
    )
    req.on('error', fail)
    req.end(init.body)
  })
}

export const cookie = (a: Answer): string => (a.headers['set-cookie'] ?? []).map((c) => c.split(';')[0]).join('; ')
