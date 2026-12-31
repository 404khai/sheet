import { cloudflare } from '@cloudflare/vite-plugin'
import { build, defineConfig, type Plugin } from 'vite'
import viteReact from '@vitejs/plugin-react'
import { fetchContributors } from './src/contributors.ts'

// Compile with the same asset and JSX transforms on both sides.
// Keep all server code outside the directory served by Workers.
function staticPages(define: Record<string, string>, preview: boolean): Plugin {
  return {
    name: 'sheet-pages',
    apply: 'build',
    generateBundle: {
      order: 'post',
      async handler(_, bundle) {
        const index = bundle['index.html']
        if (index?.type !== 'asset') throw new Error('Missing the site HTML entry.')
        const result = await build({
          configFile: false, plugins: [viteReact()], define,
          build: { ssr: 'src/prerender.tsx', outDir: 'dist-ssr', copyPublicDir: false, emitAssets: true },
        })
        if (!('output' in result)) throw new Error('Expected one server bundle.')
        for (const asset of result.output) {
          if (asset.type === 'asset' && asset.fileName.endsWith('.png')) {
            this.emitFile({ type: 'asset', fileName: asset.fileName, source: asset.source })
          }
        }
        const entry = new URL('./dist-ssr/prerender.js', import.meta.url)
        const { renderSite }: typeof import('./src/prerender') = await import(entry.href)
        const pages = renderSite(String(index.source), preview)
        for (const [fileName, source] of Object.entries(pages)) {
          if (fileName === 'index.html') index.source = source
          else this.emitFile({ type: 'asset', fileName, source })
        }
      },
    },
  }
}

export default defineConfig(async ({ command, mode, isPreview }) => {
  const snapshot = command === 'build' && mode !== 'test'
    ? await fetchContributors(AbortSignal.timeout(10_000)).catch(() => null)
    : null
  const define = { __CONTRIBUTORS__: JSON.stringify(snapshot?.people ?? []) }
  return {
    plugins: [
      viteReact(),
      command === 'serve' && !isPreview && cloudflare({ configPath: './wrangler.sponsors.jsonc', persistState: false }),
      staticPages(define, mode === 'sponsors'),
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
    define,
    server: { host: '127.0.0.1', port: 1422, strictPort: true },
  }
})
