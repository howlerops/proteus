import { http } from './http.ts'
import { start } from './overlay.ts'
import type { Runtime } from './types.ts'

const runtime = (globalThis as { __LE__?: Runtime }).__LE__
if (runtime) start(runtime, http(runtime))
