const day = 86400000
const sessionLife = 7 * day
const editLife = 30 * day
export const maxSnapshot = 4 * 1024 * 1024
const maxCache = 64 * 1024 * 1024
const maxQueue = 8 * 1024 * 1024
const chunkSize = 512 * 1024
const encoder = new TextEncoder()
const decoder = new TextDecoder('utf-8', { fatal: true })
const validId = id => typeof id === 'string' && /^[\w-]{1,80}$/.test(id)
const validName = name => typeof name === 'string' && name.trim() && [...name].length <= 200 && !/\p{Cc}/u.test(name)

function base64(bytes) {
  let text = ''
  for (let i = 0; i < bytes.length; i += 24576) text += btoa(String.fromCharCode(...bytes.subarray(i, i + 24576)))
  return text
}

function editHead(bytes) {
  const end = bytes.indexOf(10)
  if (end < 0) return
  try {
    const { id, edit, files } = JSON.parse(decoder.decode(bytes.subarray(0, end)))
    if (!validId(id) || typeof edit?.kind !== 'string' || !Array.isArray(files) || files.length > 4096) return
    if (edit.kind === 'rename' && !validName(edit.name)) return
    if (!files.every(n => Number.isSafeInteger(n) && n >= 0)) return
    if (files.reduce((sum, n) => sum + n, end + 1) === bytes.length) {
      return { id, value: edit.kind === 'rename' ? edit.name.trim() : null }
    }
  } catch {}
}

function updateSnapshot(previous, update) {
  const { change, guests, you, git, ...values } = update
  const result = { ...previous, ...values }
  if (!result.document?.nodes) return
  if (change) {
    const nodes = result.document.nodes
    if (change.rest) result.document = { ...change.rest, nodes }
    for (const id of change.gone || []) delete nodes[id]
    for (const node of change.nodes || []) Object.defineProperty(nodes, node.id, { value: node, enumerable: true, configurable: true })
  }
  return result
}

export class Sync {
  constructor(storage) {
    this.storage = storage
    this.sql = storage.sql
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS sessions (
        hash TEXT PRIMARY KEY, browser TEXT UNIQUE NOT NULL, expires INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS copies (
        path TEXT PRIMARY KEY, type TEXT NOT NULL, size INTEGER NOT NULL, expires INTEGER NOT NULL,
        epoch TEXT NOT NULL, turn INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS edits (
        seq INTEGER PRIMARY KEY AUTOINCREMENT, design TEXT NOT NULL, id TEXT NOT NULL, browser TEXT NOT NULL,
        accepted INTEGER NOT NULL, size INTEGER NOT NULL, status INTEGER NOT NULL DEFAULT 0,
        action TEXT NOT NULL, value TEXT,
        UNIQUE(design, id)
      );
      CREATE TABLE IF NOT EXISTS parts (
        key TEXT NOT NULL, part INTEGER NOT NULL, bytes BLOB NOT NULL, PRIMARY KEY(key,part)
      );
      CREATE TRIGGER IF NOT EXISTS remove_copy AFTER DELETE ON copies BEGIN
        DELETE FROM parts WHERE key = OLD.path;
      END;
      CREATE TRIGGER IF NOT EXISTS remove_edit AFTER DELETE ON edits BEGIN
        DELETE FROM parts WHERE key = 'edit:' || OLD.seq;
      END;
    `)
  }

  one(query, ...params) {
    return this.sql.exec(query, ...params).next().value
  }

  async schedule() {
    const time = this.one(`SELECT min(deadline) AS deadline FROM (
      SELECT min(expires) AS deadline FROM sessions UNION ALL SELECT min(expires) FROM copies
      UNION ALL SELECT min(accepted) + ? FROM edits
    )`, editLife)?.deadline
    if (time) await this.storage.setAlarm(time)
  }

  expire(now = Date.now()) {
    this.sql.exec('DELETE FROM sessions WHERE expires <= ?', now)
    this.sql.exec('DELETE FROM copies WHERE expires <= ?', now)
    this.sql.exec('DELETE FROM edits WHERE accepted <= ?', now - editLife)
    if (!this.one('SELECT 1 FROM sessions LIMIT 1')) this.sql.exec('DELETE FROM copies')
  }

  reconcile(browsers) {
    const now = Date.now()
    const active = new Set()
    this.storage.transactionSync(() => {
      for (const { id, sync, hash, expiresAt } of browsers) {
        if (sync !== true || !validId(id) || !Number.isSafeInteger(expiresAt)) continue
        active.add(id)
        if (expiresAt > now && typeof hash === 'string' && /^[0-9a-f]{64}$/.test(hash)) {
          this.sql.exec(`INSERT INTO sessions VALUES (?, ?, ?) ON CONFLICT(browser)
            DO UPDATE SET hash = excluded.hash, expires = min(expires,excluded.expires)`,
            hash, id, Math.min(expiresAt, now + sessionLife))
        } else {
          this.sql.exec('DELETE FROM sessions WHERE browser = ?', id)
        }
      }
      for (const { browser } of this.sql.exec('SELECT browser FROM sessions UNION SELECT browser FROM edits').toArray()) {
        if (!active.has(browser)) {
          this.sql.exec('DELETE FROM sessions WHERE browser = ?', browser)
          this.sql.exec('DELETE FROM edits WHERE browser = ?', browser)
        }
      }
      this.expire(now)
    })
  }

  session(hash) {
    return this.one('SELECT browser, expires FROM sessions WHERE hash = ? AND expires > ?', hash, Date.now())
  }

  active() {
    return this.one('SELECT browser, expires FROM sessions WHERE expires > ? ORDER BY expires DESC LIMIT 1', Date.now())
  }

  revoke(hash) {
    this.sql.exec('DELETE FROM sessions WHERE hash = ?', hash)
    this.expire()
  }

  capture(path, type, hash, epoch) {
    const events = type === 'text/event-stream'
    const text = new TextDecoder()
    let pending = ''
    let length = 0
    let searched = 0
    let chunks = []
    const stop = () => {
      chunks = null
      pending = ''
      this.forget(path)
    }
    const push = bytes => {
      if (!chunks) return
      length += bytes.length
      if (length > maxSnapshot) return stop()
      if (!events) return chunks.push(bytes)
      pending += text.decode(bytes, { stream: true })
      let end
      while ((end = pending.indexOf('\n\n', searched)) >= 0) {
        searched = 0
        const line = pending.slice(0, end)
        pending = pending.slice(end + 2)
        length = pending.length
        if (!line.startsWith('data: ')) continue
        try {
          this.remember(path, JSON.parse(line.slice(6)), this.session(hash), epoch)
        } catch { return stop() }
      }
      searched = Math.max(0, pending.length - 1)
    }
    const finish = () => {
      if (events || !chunks || !length) return
      const bytes = new Uint8Array(length)
      let at = 0
      for (const part of chunks) { bytes.set(part, at); at += part.length }
      this.store(path, type, bytes, this.session(hash), epoch)
    }
    return { push, finish }
  }

  write(key, bytes) {
    for (let i = 0; i < bytes.length; i += chunkSize) {
      this.sql.exec('INSERT INTO parts VALUES (?, ?, ?)', key, i, bytes.subarray(i, i + chunkSize))
    }
  }

  read(key, size) {
    const data = new Uint8Array(size)
    for (const { part, bytes } of this.sql.exec('SELECT part, bytes FROM parts WHERE key = ?', key)) {
      data.set(new Uint8Array(bytes), part)
    }
    return data
  }

  forget(path) {
    this.sql.exec('DELETE FROM copies WHERE path = ?', path)
  }

  store(path, type, bytes, session, epoch, turn = 0) {
    if (!session || session.expires <= Date.now()) return
    this.storage.transactionSync(() => {
      this.forget(path)
      if (bytes.length > maxSnapshot) return
      const { total } = this.one('SELECT coalesce(sum(size),0) AS total FROM copies')
      if (total + bytes.length > maxCache) return
      this.sql.exec('INSERT INTO copies VALUES (?, ?, ?, ?, ?, ?)', path, type, bytes.length, session.expires, epoch, turn)
      this.write(path, bytes)
    })
  }

  copy(path) {
    const meta = this.one('SELECT * FROM copies WHERE path = ? AND expires > ?', path, Date.now())
    if (meta) return { ...meta, bytes: this.read(path, meta.size) }
  }

  remember(path, message, session, epoch) {
    if (!session) return
    if (path === '/library') {
      if (!Array.isArray(message.designs)) return
      const heads = new Map(message.designs.map(d => [d.id, d]))
      const prior = this.copy(path)
      if (prior) {
        const { designs, kits = [] } = JSON.parse(decoder.decode(prior.bytes))
        for (const head of designs) {
          if (heads.get(head.id)?.revision !== head.revision) this.forget(`/design/${head.id}/thumbnail`)
        }
        for (const { id, at } of kits) {
          if (!message.kits?.some(kit => kit.id === id && kit.at === at)) this.forget(`/kit/${id}`)
        }
      }
      for (const { path } of this.sql.exec("SELECT path FROM copies WHERE path LIKE '/design/%'").toArray()) {
        if (!heads.has(path.split('/')[2])) this.forget(path)
      }
      this.store(path, 'application/json', encoder.encode(JSON.stringify(message)), session, epoch)
      for (const { design } of this.sql.exec('SELECT DISTINCT design FROM edits WHERE status = 200').toArray()) {
        if (!heads.has(design)) {
          this.sql.exec('DELETE FROM edits WHERE status = 200 AND design = ?', design)
        } else {
          this.sql.exec("DELETE FROM edits WHERE status = 200 AND design = ? AND action = 'visibility'", design)
        }
      }
      return
    }
    const design = path.split('/')[2]
    const prior = this.copy(path)
    const same = prior?.epoch === epoch
    if (!message.document && !same) return
    if (same && (message.turn === undefined || message.turn <= prior.turn)) {
      if (message.document && message.turn === prior.turn && session.expires > prior.expires) {
        this.sql.exec('UPDATE copies SET expires = ? WHERE path = ?', session.expires, path)
      }
      return
    }
    const next = updateSnapshot(message.document ? null : JSON.parse(decoder.decode(prior.bytes)), message)
    if (!next || next.document.id !== design) return
    this.store(path, 'application/json', encoder.encode(JSON.stringify(next)), session, epoch, next.turn ?? 0)
    if (message.document) this.sql.exec("DELETE FROM edits WHERE design = ? AND status = 200 AND action IN ('designs','edit')", design)
  }

  hasConflict(design) {
    return !!this.one('SELECT 1 FROM edits WHERE design = ? AND status >= 400 LIMIT 1', design)
  }

  overlay(design, failed = false) {
    const query = failed ? 'status >= 400' : "status < 400 AND action = 'edit'"
    return this.sql.exec(`SELECT seq,size FROM edits WHERE design = ? AND ${query} ORDER BY seq`, design)
      .toArray().map(row => base64(this.read(`edit:${row.seq}`, row.size)))
  }

  library() {
    const source = this.copy('/library')
    if (!source) return
    const library = JSON.parse(decoder.decode(source.bytes))
    const designs = new Map(library.designs.map(d => [d.id, d]))
    const visible = new Set(library.public)
    for (const { action, design, accepted, value } of this.sql.exec(`
      SELECT action,design,accepted,value FROM edits WHERE status < 400 ORDER BY seq`)) {
      if (action === 'delete') {
        designs.delete(design)
        visible.delete(design)
      } else if (action === 'visibility') {
        if (value === 'true') visible.add(design)
        else visible.delete(design)
      } else if (action === 'designs' && !designs.has(design)) {
        designs.set(design, { id: design, name: value, revision: 0, createdAt: accepted, updatedAt: accepted })
      } else if (action === 'edit' && designs.has(design)) {
        const head = designs.get(design)
        if (value !== null) head.name = value
        head.updatedAt = accepted
        head.revision++
      }
    }
    library.designs = [...designs.values()].sort((a, b) => b.updatedAt - a.updatedAt)
    library.public = [...visible]
    return library
  }

  created(design) {
    return this.one("SELECT accepted,value FROM edits WHERE design = ? AND action = 'designs' AND status < 400", design)
  }

  deleted(design) {
    return !!this.one("SELECT 1 FROM edits WHERE design = ? AND action = 'delete' AND status < 400", design)
  }

  state(path) {
    let data
    if (path === '/library') {
      data = this.library()
      if (!data) return
    } else {
      const design = path.split('/')[2]
      if (this.deleted(design)) return
      const source = this.copy(path)
      if (source) data = JSON.parse(decoder.decode(source.bytes))
      else {
        const created = this.created(design)
        if (!created) return
        const metadata = { createdAt: created.accepted, updatedAt: created.accepted }
        data = { turn: 0, document: { model: 'web', schemaVersion: 3, id: design, name: created.value, nodes: {}, roots: [], metadata }, beside: {} }
      }
      data.cloudEdits = this.overlay(design)
      data.cloudConflict = this.hasConflict(design)
    }
    return data
  }

  event(path) {
    const data = this.state(path)
    if (data) return encoder.encode(`data: ${JSON.stringify(data)}\n\n`)
  }

  enqueue(session, action, design, bytes) {
    const accepted = Date.now()
    if (!session || session.expires <= accepted) return 403
    if (bytes.length > maxSnapshot) return 507
    let id, value = null
    if (action === 'edit') {
      const head = editHead(bytes)
      if (!head) return 400
      id = head.id
      value = head.value
    } else if (action === 'designs') {
      if (bytes.length > 1024) return 400
      let asked
      try { asked = JSON.parse(decoder.decode(bytes)) } catch { return 400 }
      if (!validId(asked?.id) || !asked.id.startsWith('design_') || !validName(asked.name)) return 400
      design = asked.id
      value = asked.name
      id = ':create'
    } else if (action === 'delete') {
      if (bytes.length) return 400
      id = ':delete'
    } else if (action === 'visibility') {
      value = new TextDecoder().decode(bytes)
      if (value !== 'true' && value !== 'false') return 400
      id = ':' + crypto.randomUUID()
    } else return 503
    const existing = this.one('SELECT seq,size,status FROM edits WHERE design = ? AND id = ?', design, id)
    if (existing) {
      if (existing.status >= 400 || existing.size !== bytes.length) return 409
      const prior = this.read(`edit:${existing.seq}`, existing.size)
      return prior.every((byte, i) => byte === bytes[i]) ? 202 : 409
    }
    if (this.hasConflict(design)) return 503
    const library = this.library()
    if (!library) return 503
    const known = library.designs.some(d => d.id === design)
    if (action === 'designs' && known) return 409
    if (action !== 'designs' && !known) return 410
    if (action === 'edit' && !this.created(design) &&
      !this.one('SELECT 1 FROM copies WHERE path = ? AND expires > ?', `/design/${design}/live`, accepted)) return 503
    const { total, count } = this.one('SELECT coalesce(sum(size),0) AS total,count(*) AS count FROM edits')
    if (total + bytes.length > maxQueue || count >= 1024) return 507
    this.storage.transactionSync(() => {
      const { seq } = this.one(`INSERT INTO edits (design,id,browser,accepted,size,action,value) VALUES (?,?,?,?,?,?,?) RETURNING seq`,
        design, id, session.browser, accepted, bytes.length, action, value)
      this.write(`edit:${seq}`, bytes)
    })
    return 202
  }

  next() {
    return this.one('SELECT * FROM edits WHERE status = 0 ORDER BY seq LIMIT 1')
  }

  complete(row, status) {
    if (status === 200) {
      this.sql.exec('UPDATE edits SET status = 200 WHERE seq = ?', row.seq)
      if (!this.active()) {
        this.sql.exec('DELETE FROM edits WHERE seq = ?', row.seq)
      }
    } else if ([400, 403, 409, 410, 413].includes(status)) {
      this.sql.exec('UPDATE edits SET status = ? WHERE design = ? AND status = 0', status, row.design)
    } else {
      return false
    }
    return true
  }
}
