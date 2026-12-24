import init from './app.js'

await init({ module_or_path: `/viewer.wasm${new URL(import.meta.url).search}` })
