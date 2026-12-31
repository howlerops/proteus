import { defineConfig } from 'vite'

export default defineConfig({
  build: {
    lib: { entry: 'src/main.ts', formats: ['es'], fileName: () => 'overlay.js' },
    target: ['chrome120', 'safari17', 'firefox121'],
  },
})
