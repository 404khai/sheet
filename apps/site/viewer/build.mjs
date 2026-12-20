// Ship the client inside the native binary. Cargo builds stay offline and Rust-only.
import { build } from 'vite'
import { readFile, writeFile } from 'node:fs/promises'
import { gzipSync } from 'node:zlib'

const license = await readFile('node_modules/react/LICENSE', 'utf8')
const paperLicense = await readFile('../native/crates/sheet-shaders/data/LICENSE-paper-shaders', 'utf8')
const result = await build({
  configFile: false,
  publicDir: false,
  build: {
    write: false,
    rolldownOptions: {
      input: 'viewer/main.tsx',
    },
  },
})
const [chunk, ...rest] = result.output
if (chunk.type !== 'chunk' || rest.length) throw new Error('Expected a single viewer script')
await writeFile('viewer/viewer.js.gz', gzipSync('/*!\n' + license + '\nPaper shaders, adapted for the Sheet canvas.\n'
  + paperLicense + '\n*/\n' + chunk.code, { level: 9 }))
