import fs from 'node:fs'
import http from 'node:http'
import path from 'node:path'

const root = path.resolve(process.argv[2] ?? '.')
const doc = path.resolve(process.argv[3] ?? './spike.json')
const fonts = path.resolve(process.argv[4] ?? '../../sheet-render/fonts')
const port = Number(process.env.PORT || 8765)

const types = { '.js': 'text/javascript', '.wasm': 'application/wasm', '.json': 'application/json', '.ttf': 'font/ttf', '.html': 'text/html' }

http.createServer((req, res) => {
  const url = new URL(req.url, `http://${req.headers.host}`)
  let file
  if (url.pathname === '/spike.json') file = doc
  else if (url.pathname.startsWith('/font/')) file = path.join(fonts, path.basename(url.pathname))
  else if (url.pathname === '/') file = path.join(root, 'index.html')
  else file = path.join(root, url.pathname.replace(/^\/+/, ''))
  if (!file.startsWith(root) && file !== doc && !file.startsWith(fonts)) { res.writeHead(403); res.end(); return }
  fs.readFile(file, (error, bytes) => {
    if (error) { res.writeHead(404); res.end('not found'); return }
    res.writeHead(200, { 'content-type': types[path.extname(file)] ?? 'application/octet-stream' })
    res.end(bytes)
  })
}).listen(port, '127.0.0.1', () => console.log(`http://127.0.0.1:${port}/`))
