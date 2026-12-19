// Another assistant's export, read in the browser (docs/BACKLOG.md 16):
// files, a folder, or an archive (.zip, .tar, .tar.gz / .tgz) unpacked here
// with the browser's DecompressionStream. Only the text files that may hold
// a memory are read (Markdown, text, JSON; FILE_MAX each, TOTAL_MAX in
// all); keys and credentials (.env, auth.json, openclaw.json, credentials/…),
// conversations and settings are never read: only their name goes to the
// server, which says they were left out (agent/src/import.rs decides, the
// same lists again).

export const FILE_MAX = 256 * 1024
export const TOTAL_MAX = 3 * 1024 * 1024
export const FILES_MAX = 2000
// An archive, unpacked, at most.
const ARCHIVE_MAX = 64 * 1024 * 1024

const TEXT = /\.(md|markdown|txt|text|json)$/i
// import.rs `credentials`.
const SECRET_NAMES = ['auth.json', 'auth-profiles.json', 'credentials.json', 'openclaw.json', 'secrets.json', 'token.json', 'tokens.json', 'oauth.json', '.netrc', '.npmrc', 'id_rsa', 'id_ed25519']
const SECRET_DIRS = ['credentials', 'secrets', '.ssh', 'keys']
export function credentials(path) {
  const segs = path.toLowerCase().split(/[/\\]/)
  const name = segs.at(-1) || ''
  return name.startsWith('.env') || SECRET_NAMES.includes(name) || /\.(pem|key|p12|pfx|kdbx|keychain)$/.test(name) || segs.some((s) => SECRET_DIRS.includes(s))
}
// Conversations and settings: not read either (import.rs `class`).
const NOT_READ = /(^|\/)(sessions|transcripts|conversations|logs|cron|hooks|plugins|extensions)\/|\.jsonl$|(^|\/)(conversations|history|config|settings|package)\.json$/i

async function capped(stream, max) {
  const reader = stream.getReader()
  const parts = []
  let n = 0
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    n += value.length
    if (n > max) { reader.cancel().catch(() => {}); throw new Error('too big') }
    parts.push(value)
  }
  const out = new Uint8Array(n)
  let at = 0
  for (const p of parts) { out.set(p, at); at += p.length }
  return out
}

const utf8 = new TextDecoder()

// A .zip's entries (its central directory; stored or deflated; no ZIP64).
function unzip(buf, out) {
  const dv = new DataView(buf.buffer, buf.byteOffset, buf.byteLength)
  let end = -1
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 65535); i--) {
    if (dv.getUint32(i, true) === 0x06054b50) { end = i; break }
  }
  if (end < 0) throw new Error('Archive .zip illisible.')
  const count = dv.getUint16(end + 10, true)
  let p = dv.getUint32(end + 16, true)
  for (let k = 0; k < count && p + 46 <= buf.length; k++) {
    if (dv.getUint32(p, true) !== 0x02014b50) throw new Error('Archive .zip illisible.')
    const method = dv.getUint16(p + 10, true)
    const csize = dv.getUint32(p + 20, true)
    const usize = dv.getUint32(p + 24, true)
    const nlen = dv.getUint16(p + 28, true), xlen = dv.getUint16(p + 30, true), clen = dv.getUint16(p + 32, true)
    const off = dv.getUint32(p + 42, true)
    const path = utf8.decode(buf.subarray(p + 46, p + 46 + nlen))
    p += 46 + nlen + xlen + clen
    if (path.endsWith('/')) continue
    out.push({
      path,
      size: usize,
      read: async () => {
        const start = off + 30 + dv.getUint16(off + 26, true) + dv.getUint16(off + 28, true)
        const data = buf.subarray(start, start + csize)
        if (method === 0) return data
        if (method === 8) return capped(new Blob([data]).stream().pipeThrough(new DecompressionStream('deflate-raw')), FILE_MAX)
        throw new Error('compression inconnue')
      },
    })
  }
}

// A .tar's regular files (ustar prefix, GNU long names, pax paths).
function untar(buf, out) {
  let p = 0, long = null, pax = null
  while (p + 512 <= buf.length) {
    const h = buf.subarray(p, p + 512)
    if (h.every((b) => b === 0)) break
    const str = (a, b) => { const s = h.subarray(a, b); const z = s.indexOf(0); return utf8.decode(z < 0 ? s : s.subarray(0, z)) }
    const size = parseInt(str(124, 136).trim() || '0', 8) || 0
    const type = h[156] === 0 ? '0' : String.fromCharCode(h[156])
    let name = str(0, 100)
    const prefix = str(345, 500)
    if (str(257, 262) === 'ustar' && prefix) name = `${prefix}/${name}`
    const data = buf.subarray(p + 512, p + 512 + size)
    p += 512 + Math.ceil(size / 512) * 512
    if (type === 'L') { long = utf8.decode(data).replace(/\0[\s\S]*$/, ''); continue }
    if (type === 'x') { pax = /(?:^|\n)\d+ path=([^\n]*)\n/.exec(utf8.decode(data))?.[1] ?? null; continue }
    if (type === 'g') continue
    const path = pax ?? long ?? name
    pax = long = null
    if (type !== '0' && type !== '7') continue
    out.push({ path, size, read: async () => data })
  }
}

// The files to send (POST /memory/{scope}/import, dry_run): {path, text}
// for what was read, {path, size, skip} for the rest (skip: secret, type,
// size, total). `pasted`: text pasted in the page, as a file of its own.
export async function readExport(fileList, pasted = '') {
  const entries = []
  for (const f of fileList) {
    const n = f.name.toLowerCase()
    const rel = f.webkitRelativePath || f.name
    const archive = n.endsWith('.zip') || n.endsWith('.tar') || n.endsWith('.tgz') || n.endsWith('.tar.gz')
    if (archive && f.size > ARCHIVE_MAX) throw new Error(`L'archive ${f.name} est trop grande (${ARCHIVE_MAX >> 20} Mo au plus) : n'en gardez que la mémoire et les skills.`)
    try {
      if (n.endsWith('.zip')) unzip(new Uint8Array(await f.arrayBuffer()), entries)
      else if (n.endsWith('.tgz') || n.endsWith('.tar.gz')) untar(await capped(f.stream().pipeThrough(new DecompressionStream('gzip')), ARCHIVE_MAX), entries)
      else if (n.endsWith('.tar')) untar(new Uint8Array(await f.arrayBuffer()), entries)
      else entries.push({ path: rel, size: f.size, read: async () => new Uint8Array(await f.arrayBuffer()) })
    } catch (e) {
      throw new Error(e.message === 'too big' ? `L'archive ${f.name} est trop grande une fois ouverte.` : e.message.startsWith('Archive') ? e.message : `L'archive ${f.name} est illisible.`)
    }
  }
  if (pasted.trim()) {
    const bytes = new TextEncoder().encode(pasted)
    entries.push({ path: 'texte-colle.txt', size: bytes.length, read: async () => bytes })
  }
  const files = []
  let total = 0
  for (const e of entries.slice(0, FILES_MAX)) {
    const { path, size } = e
    if (credentials(path)) { files.push({ path, size, skip: 'secret' }); continue }
    if (!TEXT.test(path) || NOT_READ.test(path)) { files.push({ path, size, skip: 'type' }); continue }
    if (size > FILE_MAX) { files.push({ path, size, skip: 'size' }); continue }
    if (total + size > TOTAL_MAX) { files.push({ path, size, skip: 'total' }); continue }
    let bytes
    try { bytes = await e.read() } catch { files.push({ path, size, skip: 'size' }); continue }
    if (bytes.length > FILE_MAX) { files.push({ path, size: bytes.length, skip: 'size' }); continue }
    let text
    try { text = new TextDecoder('utf-8', { fatal: true }).decode(bytes) } catch { files.push({ path, size, skip: 'type' }); continue }
    total += bytes.length
    files.push({ path, size: bytes.length, text })
  }
  return files
}
