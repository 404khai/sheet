import { defineConfig } from 'vite'
import viteReact from '@vitejs/plugin-react'
import { fetchContributors } from './src/contributors.ts'

export default defineConfig(async ({ command }) => {
  const snapshot = command === 'build'
    ? await fetchContributors(AbortSignal.timeout(10_000)).catch(() => null)
    : null
  return {
    plugins: [viteReact()],
    define: { __CONTRIBUTORS__: JSON.stringify(snapshot?.people ?? []) },
    server: { host: '127.0.0.1', port: 1422, strictPort: true },
  }
})
