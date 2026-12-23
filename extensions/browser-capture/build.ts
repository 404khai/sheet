import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import ts from 'typescript'

rmSync('dist', { recursive: true, force: true })
mkdirSync('dist')
mkdirSync('generated', { recursive: true })

for (const name of ['capture', 'picker', 'background']) {
  const script = ts.transpileModule(readFileSync(`${name}.ts`, 'utf8'), {
    compilerOptions: {
      module: ts.ModuleKind.None,
      target: ts.ScriptTarget.ES2022,
      newLine: ts.NewLineKind.LineFeed,
      removeComments: true,
    },
  })
  writeFileSync(`generated/${name}.js`, script.outputText)
  copyFileSync(`generated/${name}.js`, `dist/${name}.js`)
}
for (const file of ['manifest.json', 'blocked.html']) copyFileSync(file, `dist/${file}`)
for (const file of ['Allo-Latin.woff2', 'allo-license.txt']) copyFileSync(`../../apps/site/public/fonts/${file}`, `dist/${file}`)
for (const size of [16, 32, 48, 128]) copyFileSync(`../../apps/native/apps/sheet/icons/linux/${size}.png`, `dist/${size}.png`)
