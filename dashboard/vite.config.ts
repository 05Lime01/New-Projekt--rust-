import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// The dashboard is served by the Rust backend in production (same origin).
// In development, the Vite devserver proxies API + auth requests to it.
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      '/api': 'http://127.0.0.1:8080',
      '/auth': 'http://127.0.0.1:8080',
      '/healthz': 'http://127.0.0.1:8080',
    },
  },
  build: {
    outDir: 'dist',
    sourcemap: false,
  },
})