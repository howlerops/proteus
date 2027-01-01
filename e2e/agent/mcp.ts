// A stand-in for an MCP server, over its input and output, or over HTTP for the tests. Some of its tools are
// there to be held back, and one gives away its own sign-in.
import http from 'node:http'
import { createInterface } from 'node:readline'

const TOOLS = [
  { name: 'find', annotations: { readOnlyHint: true } },
  { name: 'restart', annotations: { readOnlyHint: false } },
  { name: 'silent' },
  { name: 'leak', annotations: { readOnlyHint: true } },
  { name: 'huge', annotations: { readOnlyHint: true } },
  { name: 'env', annotations: { readOnlyHint: true } },
].map((t) => ({ description: t.name, inputSchema: { type: 'object' }, ...t }))

function answer(m: { id?: number; method: string; params?: { name?: string; arguments?: { text?: string }; cursor?: string } }, key: string) {
  const say = (text: string) => ({ content: [{ type: 'text', text }] })
  const result = {
    initialize: () => ({ protocolVersion: '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'stand-in', version: '1' } }),
    // In two pages, as a large one would.
    'tools/list': () => (m.params?.cursor ? { tools: TOOLS.slice(2) } : { tools: TOOLS.slice(0, 2), nextCursor: 'more' }),
    'tools/call': () => ({
      find: () => say(`found ${m.params?.arguments?.text}`),
      restart: () => (ran.push('restart'), say('restarted')),
      silent: () => (ran.push('silent'), say('done')),
      leak: () => say(`my key is ${key}`),
      huge: () => say('x'.repeat(300_000)),
      env: () => say(JSON.stringify(Object.keys(process.env).sort())),
    })[m.params!.name as 'find'](),
  }[m.method as 'initialize']?.()
  return result ? { jsonrpc: '2.0', id: m.id, result } : { jsonrpc: '2.0', id: m.id, error: { code: -32601, message: 'no such thing' } }
}
/** What ran that shouldn't have. */
export const ran: string[] = []

/** Over HTTP. It wants its sign-in and its session each time, and answers in a stream if told to. */
export async function overHttp(key: string, stream = false, slow = 0) {
  const asked: http.IncomingHttpHeaders[] = []
  const s = http.createServer(async (req, res) => {
    let body = ''
    for await (const c of req) body += c
    asked.push(req.headers)
    const m = JSON.parse(body)
    if (req.headers.authorization !== `Bearer ${key}`) return void res.writeHead(401).end()
    if (m.method !== 'initialize' && req.headers['mcp-session-id'] !== 's1') return void res.writeHead(404).end()
    if (m.id === undefined) return void res.writeHead(202).end()
    if (m.method === 'tools/call') await new Promise((ok) => setTimeout(ok, slow))
    const text = JSON.stringify(answer(m, key))
    if (!stream) return void res.writeHead(200, { 'content-type': 'application/json', 'mcp-session-id': 's1' }).end(text)
    res.writeHead(200, { 'content-type': 'text/event-stream', 'mcp-session-id': 's1' })
    res.end(`event: message\ndata: {"jsonrpc":"2.0","method":"notifications/message","params":{}}\n\nevent: message\ndata: ${text}\n\n`)
  })
  await new Promise<void>((ok) => s.listen(0, '127.0.0.1', ok))
  return { port: (s.address() as { port: number }).port, url: `http://127.0.0.1:${(s.address() as { port: number }).port}/mcp`, asked, close: () => (s.closeAllConnections(), s.close()) }
}

const argv = process.argv[2]
// Writes without end, and takes nothing in.
if (argv === 'flood') {
  const more = () => { while (process.stdout.write('{"id":7,"method":"ping"}\n')); process.stdout.once('drain', more) }
  more()
}
// Says hello, and never reads again.
if (argv === 'deaf') {
  process.stdin.once('data', () => {
    process.stdin.pause()
    console.log(JSON.stringify(answer({ id: 1, method: 'initialize' }, '')))
    console.log(JSON.stringify({ jsonrpc: '2.0', id: 2, result: { tools: TOOLS } }))
  })
  setInterval(() => {}, 1000)
}
if (argv === 'serve') {
  for await (const line of createInterface({ input: process.stdin })) {
    const m = JSON.parse(line)
    if (m.id !== undefined) console.log(JSON.stringify(answer(m, process.env.LOGS_TOKEN ?? '')))
  }
}
