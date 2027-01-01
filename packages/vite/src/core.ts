import { readFileSync } from 'node:fs'

/** The Rust core, compiled to WebAssembly so the plugin needs no install step on any platform. */
export interface Core {
  mark(source: string, path: string, file: number): string
  instrument(source: string, path: string, file: number, runtime: string): string
  policy(json: string): Policy
  version(): { scan: number }
}
export interface Policy {
  words: string[]
  classFunctions: string[]
  looks: { name: string; options: { name: string; class: string }[] }[]
}
interface Exports {
  memory: WebAssembly.Memory
  alloc(len: number): number
  free(ptr: number, len: number): void
  call(ptr: number, len: number): number
}

let core: Core | undefined

export function loadCore(): Core {
  if (core) return core
  const module = new WebAssembly.Module(readFileSync(new URL('../core.wasm', import.meta.url)))
  // A dependency of the compiler declares a few browser imports it never calls on this path.
  const imports: Record<string, Record<string, () => never>> = {}
  for (const i of WebAssembly.Module.imports(module)) {
    ;(imports[i.module] ??= {})[i.name] = () => {
      throw new Error(`proteus core: unexpected call to ${i.name}`)
    }
  }
  const wasm = new WebAssembly.Instance(module, imports).exports as unknown as Exports
  const encoder = new TextEncoder()
  const decoder = new TextDecoder()
  const call = (op: object): unknown => {
    const input = encoder.encode(JSON.stringify(op))
    const ptr = wasm.alloc(input.length)
    new Uint8Array(wasm.memory.buffer, ptr, input.length).set(input)
    const out = wasm.call(ptr, input.length)
    const len = new DataView(wasm.memory.buffer).getUint32(out, true)
    const answer = JSON.parse(decoder.decode(new Uint8Array(wasm.memory.buffer, out + 4, len))) as { ok?: unknown; error?: string }
    wasm.free(out, len + 4)
    if (answer.error !== undefined) throw new Error(answer.error)
    return answer.ok
  }
  core = {
    mark: (source, path, file) => call({ op: 'mark', source, path, file }) as string,
    instrument: (source, path, file, runtime) => call({ op: 'instrument', source, path, file, runtime }) as string,
    policy: (json) => call({ op: 'policy', json }) as Policy,
    version: () => call({ op: 'version' }) as { scan: number },
  }
  return core
}
