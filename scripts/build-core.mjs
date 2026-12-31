// Compiles the Rust core to one WebAssembly file for the Vite plugin.
import { execFileSync } from 'node:child_process'
import { copyFileSync } from 'node:fs'
const target = 'wasm32-unknown-unknown'
execFileSync('cargo', ['build', '-p', 'proteus-core', '--lib', '--profile', 'wasm', '--target', target, '--locked'], { stdio: 'inherit' })
copyFileSync(`target/${target}/wasm/proteus_core.wasm`, 'packages/vite/core.wasm')
