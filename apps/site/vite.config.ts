import { cloudflare } from '@cloudflare/vite-plugin'
import { defineConfig } from 'vite'
import viteReact from '@vitejs/plugin-react'
import { fetchContributors } from './src/contributors.ts'

export default defineConfig(async ({ command, mode, isPreview }) => {
  const snapshot = command === 'build'
    ? await fetchContributors(AbortSignal.timeout(10_000)).catch(() => null)
    : null
  return {
    plugins: [
      viteReact(),
      command === 'serve' && !isPreview && cloudflare({ configPath: './wrangler.sponsors.jsonc', persistState: false }),
      mode === 'sponsors' && {
        name: 'sponsor-preview',
        transformIndexHtml: () => [{ tag: 'meta', attrs: { name: 'robots', content: 'noindex, nofollow' } }],
      },
    ],
    build: {
      outDir: mode === 'sponsors' ? '.wrangler/sponsor-preview' : 'dist',
      // Cache the shared UI runtime independently of copy and contributor updates.
      // Three.js and Paper Shaders stay in their own on-demand chunks.
      rolldownOptions: {
        output: {
          codeSplitting: {
            groups: [{ name: 'ui', test: /node_modules\/(react|react-dom|scheduler|framer-motion|motion[^/]*)\// }],
          },
        },
      },
    },
    define: { __CONTRIBUTORS__: JSON.stringify(snapshot?.people ?? []) },
    server: { host: '127.0.0.1', port: 1422, strictPort: true },
  }
})
