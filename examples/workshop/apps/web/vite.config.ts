import { live } from '@howlerops/proteus-vite'
import tailwindcss from '@tailwindcss/vite'
import { tanstackRouter } from '@tanstack/router-plugin/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

export default defineConfig({
  plugins: [
    // Ships built files, so the editor build points at its source instead.
    live({ sources: { '@workshop/notices': 'examples/workshop/packages/notices/src/index.tsx' } }),
    tanstackRouter({ target: 'react', autoCodeSplitting: true }),
    react(),
    tailwindcss(),
  ],
  server: { proxy: { '/graphql': 'http://127.0.0.1:4401' } },
})
