import react from '@vitejs/plugin-react'
import { defineConfig } from 'vitest/config'

// https://vite.dev/config/
const host = process.env.TAURI_DEV_HOST

export default defineConfig({
  plugins: [react()],
  // Tauri expects a fixed port and will fail if it's already in use.
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    // The User Manual bundles pages of the docs site (../site).
    fs: { allow: ['..'] },
    watch: {
      // Don't watch src-tauri, it has its own dev-server reload via cargo.
      ignored: ['**/src-tauri/**'],
    },
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
  },
})
