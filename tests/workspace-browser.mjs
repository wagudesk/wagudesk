// The code workspace in a real browser (headless Chromium), on a local
// stack: what tests/agent.mjs and tests/vm-ops.mjs cannot run (unkernel and
// the OPFS disk only run in a browser). docs/PROJECT.md §11c.
// Run through tests/workspace-browser.sh (it finds the port, the password
// and a git token).
// env: CHROMIUM, PUPPETEER (puppeteer-core's ESM entry), CHAT (the local
//      stack's origin, http://127.0.0.1:<port>), LOGIN, PASSWORD (basic
//      auth), CUSTOMER (container names), SITE_MCP and MCP_BEARER (mcp-site
//      and LOGIN's bearer: the proposal's branch), GIT_TOKEN (mcp-git access for
//      LOGIN to the workspace repository) or LLM_CONTROL (a fake model's
//      control URL, tests/fake-llm.mjs: the clone then goes through the chat
//      and the vm_git_clone tool), SHOTS=<dir> (optional screenshots).
// Checks: the machine boots in the page; the size settings applied at boot
// (CPUs, memory, disk); files and root changes kept across a reload, the
// terminal's screen back; the editor (list, open, edit, Ctrl+S, the
// "changed meanwhile" question); a real git push from the VM through
// git.internal to a proposal's branch (wagu/<id> accepted; main, a new
// branch and a broken site refused, with their reasons; what mcp-git holds); "Réinitialiser" (files gone, settings kept);
// a second tab gets a temporary machine.
import http from 'node:http'
import net from 'node:net'
import { spawnSync } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { randomUUID, randomBytes } from 'node:crypto'

const { CHROMIUM, PUPPETEER, CHAT, LOGIN, PASSWORD, CUSTOMER, GIT_TOKEN, LLM_CONTROL, SITE_MCP, MCP_BEARER, SHOTS } = process.env
for (const [k, v] of Object.entries({ CHROMIUM, PUPPETEER, CHAT, LOGIN, PASSWORD, CUSTOMER, SITE_MCP, MCP_BEARER })) if (!v) { console.error(`${k} not set`); process.exit(2) }
if (!GIT_TOKEN && !LLM_CONTROL) { console.error('GIT_TOKEN or LLM_CONTROL'); process.exit(2) }
const { default: puppeteer } = await import(PUPPETEER)

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(typeof detail === 'string' ? detail : JSON.stringify(detail)).slice(0, 1500)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const BOOT = 240_000

// A small proxy that adds the basic auth, like a browser that signed in
// (credentials in the URL break fetch(); page.authenticate does not cover
// the service worker): the page's origin is the proxy's.
const target = new URL(CHAT)
const auth = 'Basic ' + Buffer.from(`${LOGIN}:${PASSWORD}`).toString('base64')
const proxy = http.createServer((req, res) => {
  const up = http.request({ host: target.hostname, port: target.port, method: req.method, path: req.url, headers: { ...req.headers, authorization: auth } }, (r) => {
    res.writeHead(r.statusCode, r.headers)
    r.pipe(res)
  })
  up.on('error', () => { res.writeHead(502); res.end() })
  req.pipe(up)
})
proxy.on('upgrade', (req, sock, head) => {
  const up = net.connect(Number(target.port), target.hostname, () => {
    const h = { ...req.headers, authorization: auth }
    up.write(`${req.method} ${req.url} HTTP/1.1\r\n` + Object.entries(h).map(([k, v]) => `${k}: ${v}`).join('\r\n') + '\r\n\r\n')
    if (head?.length) up.write(head)
    up.pipe(sock); sock.pipe(up)
  })
  up.on('error', () => sock.destroy()); sock.on('error', () => up.destroy())
})
await new Promise((r) => proxy.listen(0, '127.0.0.1', r))
const ORIGIN = `http://127.0.0.1:${proxy.address().port}`

const profile = mkdtempSync(join(tmpdir(), 'wgd-browser-'))
const browser = await puppeteer.launch({ executablePath: CHROMIUM, headless: true, userDataDir: profile, args: ['--no-sandbox'], protocolTimeout: 600_000 })
const dialogs = []
async function newPage() {
  const p = await browser.newPage()
  await p.setViewport({ width: 1400, height: 1000 })
  p.on('dialog', (d) => { dialogs.push(d.message()); void d.accept() })
  p.on('pageerror', (e) => log('PAGEERROR', e.message))
  p.on('pageerror', (e) => log('page error:', e.message))
  return p
}
const shot = async (p, name) => { if (SHOTS) await p.screenshot({ path: join(SHOTS, `${name}.png`) }).catch(() => {}) }

/** The VM's frame (the newest), once its machine is ready (the drawer's state). */
async function ready(p, what) {
  try {
    await p.waitForFunction(() => document.querySelector('.drawer .state')?.dataset.state === 'ready', { timeout: BOOT, polling: 500 })
  } catch {
    const st = await p.$eval('.drawer .state', (e) => `${e.dataset.state}: ${e.textContent}`).catch(() => '?')
    throw new Error(`${what}: the machine is not ready (${st})`)
  }
  const f = p.frames().filter((f) => f.url().includes('/vm/frame.html')).pop()
  await f.waitForFunction(() => !!window.wgdVm, { timeout: 30_000 })
  return f
}
const state = (p) => p.$eval('.drawer .state', (e) => e.textContent.trim())
/** A command in the VM (as `user`, in ~/work): { code, out }. */
async function sh(f, command, timeoutMs = 120_000) {
  const r = await f.evaluate((c, t) => window.wgdVm.exec(c, { timeoutMs: t }), command, timeoutMs)
  const m = /^exit (\d+)\n?([\s\S]*)$/.exec(r)
  return { code: m ? Number(m[1]) : -1, out: m ? m[2] : r }
}
async function click(p, selector, text) {
  const ok = await p.evaluate((s, t) => {
    const b = [...document.querySelectorAll(s)].find((e) => e.textContent.includes(t))
    b?.click()
    return !!b
  }, selector, text)
  if (!ok) throw new Error(`no ${selector} "${text}"`)
}

/** A minimal MCP client (streamable HTTP), as tests/compta-mcp.mjs; the
 * server's own Host name (mcp-site:8000: rmcp checks it), its address in the URL. */
async function mcp(url, bearer) {
  let session = null, id = 0
  const u = new URL(url)
  const post = (body) => new Promise((resolve, reject) => {
    const req = http.request({ host: u.hostname, port: u.port, path: u.pathname, method: 'POST', headers: {
      Host: 'mcp-site:8000', Authorization: `Bearer ${bearer}`, 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'mcp-session-id': session } : {}) } }, (r) => {
      let text = ''
      r.setEncoding('utf8')
      r.on('data', (d) => { text += d })
      r.on('end', () => {
        try { resolve(done(r, text)) } catch (e) { reject(e) }
      })
    })
    req.on('error', reject)
    req.end(JSON.stringify(body))
    const done = (r, text) => {
    session ??= r.headers['mcp-session-id']
    if (r.statusCode >= 300) throw new Error(`HTTP ${r.statusCode}: ${text}`)
    if (body.id == null) return null
    const json = (r.headers['content-type'] ?? '').includes('event-stream')
      ? text.split('\n').filter((l) => l.startsWith('data:') && l.slice(5).trim()).map((l) => JSON.parse(l.slice(5))).find((m) => m.id === body.id)
      : JSON.parse(text)
    if (json.error) throw new Error(JSON.stringify(json.error))
    return json.result
    }
  })
  await post({ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '0' } } })
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    call: async (name, args = {}) => {
      const r = await post({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } })
      return { error: !!r.isError, text: r.content?.map((c) => c.text).join('\n') ?? '' }
    }
  }
}

const mark = randomBytes(4).toString('hex')
try {
  const page = await newPage()
  await page.goto(ORIGIN + '/', { waitUntil: 'networkidle2' })
  const me = await page.evaluate(() => fetch('/api/v1/me').then((r) => r.json()))
  check(me.login === LOGIN && me.code, `the page signed in as ${LOGIN}, code workspace on`, me)
  check(await page.evaluate(() => crossOriginIsolated), 'the page is cross-origin isolated (several CPUs possible)')

  // ---------- boot, then the size settings ----------
  await page.waitForSelector('button.term')
  await page.click('button.term')
  let f = await ready(page, 'first boot')
  check(true, `the machine booted in the page: ${await state(page)}`)
  const before = await sh(f, 'nproc; awk \'/MemTotal/ {print $2}\' /proc/meminfo; df -m / | tail -n 1 | awk \'{print $2}\'')
  log('default size:', before.out.trim().replace(/\n/g, ' '))
  await shot(page, '1-booted')

  await click(page, '.drawer .bar button', 'Réglages')
  await page.waitForSelector('.settings select')
  const sel = await page.$$('.settings select')
  await sel[0].select('1')
  await sel[1].select('1536')
  await sel[2].select('8')
  await shot(page, '2-settings')
  await click(page, '.settings button', 'Enregistrer et redémarrer')
  await sleep(1000)
  f = await ready(page, 'restart with the new size')
  const st = await state(page)
  const size = (await sh(f, 'nproc; awk \'/MemTotal/ {print $2}\' /proc/meminfo; df -m / | tail -n 1 | awk \'{print $2}\'')).out.trim().split('\n').map(Number)
  check(size[0] === 1 && /1 CPU/.test(st), 'settings at boot: 1 CPU (nproc and the drawer)', { size, st })
  check(size[1] > 1200 * 1024 && size[1] <= 1536 * 1024 && /1\.5 Go/.test(st), 'settings at boot: 1.5 GiB of memory (MemTotal)', { size, st })
  check(size[2] > 7000 && size[2] <= 8192, 'settings at boot: an 8 GiB disk (df; the base size is ~4 GiB)', size)
  const saved = await page.evaluate((l) => localStorage.getItem(`wgd-vm-config:${l}`), LOGIN)
  check(saved && JSON.parse(saved).cpus === 1, 'the size is kept in this browser (localStorage)', saved)

  // ---------- files across a reload ----------
  let r = await sh(f, `mkdir -p ~/work/notes && printf 'kept %s\\n' ${mark} > ~/work/notes/keep.txt && sudo sh -c 'echo root-${mark} > /usr/local/bin/wgd-mark' && echo marker-${mark} && sync`)
  check(r.code === 0, 'a file in ~/work and a root change written', r)
  await sleep(4000) // written data reaches the disk within ~2 s
  await page.reload({ waitUntil: 'networkidle2' })
  f = await ready(page, 'boot after the reload')
  check(await page.$eval('.drawer', (d) => !d.hidden), 'after a reload the drawer is open again and the machine started')
  r = await sh(f, 'cat ~/work/notes/keep.txt; cat /usr/local/bin/wgd-mark')
  check(r.out.includes(`kept ${mark}`), 'the file is still there after the reload', r)
  check(r.out.includes(`root-${mark}`), "the root's change is still there after the reload", r)
  const screen = await f.$eval('#term', (e) => e.textContent)
  check(screen.includes('page rechargée'), "the terminal's screen comes back with the separator", screen.slice(-300))
  await shot(page, '3-reloaded')

  // ---------- the editor ----------
  await click(page, '.drawer .tabs button', 'Fichiers')
  const listed = (name) => page.waitForFunction((n) => [...document.querySelectorAll('.ed .files li button')].some((b) => b.textContent.includes(n)), { timeout: 30_000 }, name)
  await listed('notes')
  await click(page, '.ed .files li button', 'notes')
  await listed('keep.txt')
  check(true, 'the editor lists ~/work and its folders')
  await click(page, '.ed .files li button', 'keep.txt')
  await page.waitForFunction((m) => document.querySelector('.ed .cm-content')?.textContent.includes(`kept ${m}`), { timeout: 30_000 }, mark)
  check(true, 'a file opens in CodeMirror')
  await page.click('.ed .cm-content')
  await page.keyboard.down('Control'); await page.keyboard.press('End'); await page.keyboard.up('Control')
  await page.keyboard.type(`edited ${mark}\n`)
  check(await page.$eval('.ed .bar .name', (e) => e.textContent.endsWith('•')), 'an edit marks the file changed')
  await page.keyboard.down('Control'); await page.keyboard.press('s'); await page.keyboard.up('Control')
  await page.waitForFunction(() => !document.querySelector('.ed .bar .name').textContent.endsWith('•'), { timeout: 30_000 })
  r = await sh(f, 'cat ~/work/notes/keep.txt')
  check(r.out.includes(`kept ${mark}`) && r.out.includes(`edited ${mark}`), 'Ctrl+S saved it in the machine', r)
  await shot(page, '4-editor')
  // Changed meanwhile (the assistant): the editor asks before overwriting.
  await sh(f, `echo 'by the assistant' >> ~/work/notes/keep.txt`)
  const nd = dialogs.length
  await page.click('.ed .cm-content')
  await page.keyboard.type(`second ${mark}\n`)
  await click(page, '.ed .bar button', 'Enregistrer')
  await page.waitForFunction(() => !document.querySelector('.ed .bar .name').textContent.endsWith('•'), { timeout: 30_000 })
  check(dialogs.slice(nd).some((d) => d.includes('a changé dans la machine')), 'saving over a change made meanwhile asks first', dialogs.slice(nd))
  r = await sh(f, 'cat ~/work/notes/keep.txt')
  check(r.out.includes(`second ${mark}`) && !r.out.includes('by the assistant'), "accepted: the editor's version is saved", r)
  // Images shown, other binary files offered for download; in the tree, under their folder.
  await sh(f, `mkdir -p ~/work/notes/media && echo iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC | base64 -d > ~/work/notes/media/dot.png && head -c 2000 /dev/zero > ~/work/notes/media/blob.bin`)
  await click(page, '.ed .bar button', '↻ Liste')
  await listed('media')
  await click(page, '.ed .files li button', 'media')
  await listed('dot.png')
  const indent = await page.evaluate(() => { const b = [...document.querySelectorAll('.ed .files li button')]; const pad = (n) => parseFloat(b.find((x) => x.textContent.includes(n))?.style.paddingLeft ?? '0'); return [pad('notes'), pad('media'), pad('dot.png')] })
  check(indent[0] < indent[1] && indent[1] < indent[2], 'the editor shows a tree (notes > media > dot.png)', indent)
  await click(page, '.ed .files li button', 'dot.png')
  await page.waitForFunction(() => document.querySelector('.ed .media img')?.naturalWidth === 8, { timeout: 30_000 }).catch(() => {})
  check(await page.evaluate(() => document.querySelector('.ed .media img')?.naturalWidth === 8), 'an image opens as an image (8×8 PNG)')
  await shot(page, '4b-image')
  await click(page, '.ed .files li button', 'blob.bin')
  await page.waitForFunction(() => /Fichier binaire/.test(document.querySelector('.ed .media')?.textContent ?? ''), { timeout: 30_000 }).catch(() => {})
  check(await page.evaluate(() => /Fichier binaire/.test(document.querySelector('.ed .media')?.textContent ?? '') && !!document.querySelector('.ed .bar button:not([disabled])[title="Télécharger ce fichier"]')), 'a binary file: no preview, « Télécharger »')
  // Managing files from the tab (UI-2): a new file, renamed, a file dropped in, found by name, the image zoomed, deleted.
  await click(page, '.ed .files li button', 'keep.txt')
  await page.click('.ed .tools button[aria-label="Nouveau fichier"]')
  await page.waitForSelector('#files-name', { timeout: 10_000 })
  await page.type('#files-name', `new-${mark}.md`)
  await page.waitForFunction((m) => document.querySelector('#files-name')?.value === `new-${m}.md` && !document.querySelector('.ed .naming button')?.disabled, { timeout: 10_000 }, mark)
  await click(page, '.ed .naming button', 'Créer')
  r = null
  for (let i = 0; i < 30 && !r?.out?.includes(`new-${mark}.md`); i++) { await new Promise((ok) => setTimeout(ok, 500)); r = await sh(f, 'ls ~/work/notes') }
  check(r.out.includes(`new-${mark}.md`), 'a new file, created from the tab (next to the open one)', [r, await page.evaluate(() => ({ bar: document.querySelector('.ed .bar')?.innerText, value: document.querySelector('#files-name')?.value }))])
  await page.click('.ed .bar button[title="Renommer ce fichier"]')
  await page.waitForSelector('#files-name', { timeout: 10_000 })
  await page.click('#files-name', { clickCount: 3 })
  await page.type('#files-name', `renamed-${mark}.md`)
  await page.keyboard.press('Enter')
  for (let i = 0; i < 30 && !r?.out?.includes(`renamed-${mark}.md`); i++) { await new Promise((ok) => setTimeout(ok, 500)); r = await sh(f, 'ls ~/work/notes') }
  check(r.out.includes(`renamed-${mark}.md`) && !r.out.includes(`new-${mark}.md`), 'renamed from the tab', r)
  const up = await page.$('.ed .tools input[type=file]')
  const upPath = `/tmp/wgd-upload-${mark}.txt`
  writeFileSync(upPath, `uploaded ${mark}\n`)
  await up.uploadFile(upPath)
  for (let i = 0; i < 30 && !r?.out?.includes(`uploaded ${mark}`); i++) { await new Promise((ok) => setTimeout(ok, 500)); r = await sh(f, `cat ~/work/notes/wgd-upload-${mark}.txt 2>/dev/null`) }
  check(r.out.includes(`uploaded ${mark}`), 'a file dropped in from the computer (button), in the open file\'s folder', r)
  await page.type('#files-find', 'dot')
  await page.waitForFunction(() => [...document.querySelectorAll('.ed .files li button')].some((b) => /media\/dot\.png/.test(b.textContent)), { timeout: 15_000 }).catch(() => {})
  check(await page.evaluate(() => [...document.querySelectorAll('.ed .files li button')].some((b) => /media\/dot\.png/.test(b.textContent))), 'found by name (BusyBox find): notes/media/dot.png')
  await click(page, '.ed .files li button', 'dot.png')
  await page.waitForSelector('.ed .media .imgbtn', { timeout: 15_000 })
  await page.click('.ed .media .imgbtn')
  check(await page.evaluate(() => document.querySelector('.ed .media .imgbtn')?.classList.contains('zoom')), 'the image in real size on a click')
  await shot(page, '4c-files-manage')
  await page.click('#files-find', { clickCount: 3 }); await page.keyboard.press('Backspace')
  await page.waitForFunction((m) => [...document.querySelectorAll('.ed .files li button')].some((b) => b.textContent.includes(`renamed-${m}.md`)), { timeout: 15_000 }, mark)
  await click(page, '.ed .files li button', `renamed-${mark}.md`)
  await page.waitForFunction((m) => document.querySelector('.ed .bar .name')?.textContent.includes(`renamed-${m}.md`) && !document.querySelector('.ed .bar button[title="Supprimer ce fichier"]')?.disabled, { timeout: 15_000 }, mark)
  await page.click('.ed .bar button[title="Supprimer ce fichier"]')
  await page.waitForFunction(() => [...document.querySelectorAll('.ed .bar button')].some((b) => b.textContent.trim() === 'Supprimer'), { timeout: 10_000 })
  await click(page, '.ed .bar button', 'Supprimer')
  for (let i = 0; i < 30 && r?.out?.includes(`renamed-${mark}.md`) !== false; i++) { await new Promise((ok) => setTimeout(ok, 500)); r = await sh(f, 'ls ~/work/notes') }
  check(!r.out.includes(`renamed-${mark}.md`), 'deleted from the tab (after « Supprimer » in the page)', r)
  await click(page, '.drawer .tabs button', 'Terminal')

  // ---------- git push from the VM ----------
  // The site's proposal first (mcp-site, as the assistant does): its branch
  // wagu/<id> is where the site's work goes; branches are not created by a push.
  const site = await mcp(SITE_MCP, MCP_BEARER)
  const started = await site.call('proposal_start', { title: `Test navigateur ${mark}` })
  const pid = /[a-z0-9][a-z0-9-]*-[0-9a-f]{4}\b/.exec(started.text)?.[0]
  check(!started.error && pid, `a proposal started (mcp-site): wagu/${pid}`, started)
  const branch = `wagu/${pid}`
  if (LLM_CONTROL) {
    // Through the chat: the (fake) model calls vm_git_clone, the agent
    // relays it to this page's machine.
    await fetch(`${LLM_CONTROL}/__script`, { method: 'POST', body: JSON.stringify([{ tool: 'code__vm_git_clone', args: { repo: 'workspace', branch } }, { text: 'cloné' }]) })
    const tid = randomUUID()
    const res = await page.evaluate(async (tid, mid) => {
      await fetch(`/api/v1/threads/${tid}`, { method: 'PUT' })
      const r = await fetch(`/api/v1/threads/${tid}/messages`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ id: mid, text: 'Clone le dépôt workspace dans la machine.' }) })
      return r.status
    }, tid, randomUUID())
    let t = null
    for (let i = 0; i < 120; i++) {
      await sleep(2000)
      t = await page.evaluate((tid) => fetch(`/api/v1/threads/${tid}`).then((r) => r.json()), tid)
      if (!t.running && JSON.stringify(t).includes('cloné')) break
    }
    const s = JSON.stringify(t)
    check(res === 202 && s.includes('cloned into ~/work/workspace') && !/Bearer [A-Za-z0-9]/.test(s), 'vm_git_clone through the chat: cloned in the page, on the branch, token masked', s.slice(-1500))
  } else {
    // The same commands as vm_git_clone (agent/src/vm/mod.rs), token from the wrapper.
    r = await sh(f, `set -e; grep -q ' git.internal$' /etc/hosts || echo '192.0.2.81 git.internal' | sudo tee -a /etc/hosts >/dev/null
cd ~/work; H='Authorization: Bearer ${GIT_TOKEN}'
git -c http.extraHeader="$H" clone -q http://git.internal/r/workspace workspace; cd workspace; git config http.extraHeader "$H"
git config user.name '${LOGIN}'; git config user.email '${LOGIN}@example.test'; git config push.default current
git switch -q -c '${branch}' --track 'origin/${branch}'; git log -1 --oneline`, 300_000)
    check(r.code === 0, 'git clone of the workspace through git.internal (WISP), on the branch', r.out.replaceAll(GIT_TOKEN, '<token>'))
  }
  const git = (cmd) => sh(f, `cd ~/work/workspace && { ${cmd}; } 2>&1`, 300_000)
  const remote = (out) => out.split('\n').filter((l) => /remote:|!|error/.test(l)).join(' | ').slice(0, 500)
  const head = (b) => spawnSync('docker', ['exec', `wagudesk-${CUSTOMER}-mcp-git-1`, 'git', '-C', '/repos/workspace.git', 'rev-parse', '--verify', '-q', `refs/heads/${b}`], { encoding: 'utf8' }).stdout.trim()

  // ---------- the editor in a git repository (7C): tabs, git marks, differences ----------
  // A new file and a deleted tracked one, made in the terminal's place; all put back afterwards.
  r = await git(`printf 'brouillon ${mark}\\n' > notes-${mark}.txt && rm README.md && git status --porcelain`)
  check(r.code === 0 && /\?\? notes-/.test(r.out) && / D README.md/.test(r.out), 'the repository has a new and a deleted file', r)
  await click(page, '.drawer .tabs button', 'Fichiers')
  await page.waitForSelector('.ed .ftab', { timeout: 15_000 })
  check(await page.evaluate(() => [...document.querySelectorAll('.ed .ftab')].some((t) => t.textContent.includes('keep.txt'))), 'the open tabs are kept across the drawer\'s « Terminal » tab (keep.txt)')
  /** A tree row by its exact name, clicked once it shows. */
  const row = async (n) => {
    await page.waitForFunction((n) => [...document.querySelectorAll('.ed .files li button')].some((b) => b.querySelector('.n')?.textContent === n), { timeout: 30_000 }, n)
    await page.evaluate((n) => [...document.querySelectorAll('.ed .files li button')].find((b) => b.querySelector('.n')?.textContent === n).click(), n)
  }
  const rowHas = (n, sel) => page.waitForFunction((n, sel) => [...document.querySelectorAll('.ed .files li button')].some((b) => b.querySelector('.n')?.textContent === n && b.querySelector(sel)), { timeout: 30_000 }, n, sel).then(() => true, () => false)
  await click(page, '.ed .bar button', '↻ Liste')
  await row('workspace')
  check(await rowHas(`notes-${mark}.txt`, '.g.gN'), 'git status in the tree: a new file marked « ? »')
  check(await page.waitForFunction(() => [...document.querySelectorAll('.ed .files li.ghost')].some((g) => g.textContent.includes('README.md') && g.querySelector('.g.gD')), { timeout: 15_000 }).then(() => true, () => false), 'git status in the tree: a deleted file shown struck out, marked « D »')
  check(await rowHas('workspace', '.gdot'), 'git status in the tree: the repository\'s folder says it holds changes')
  // Two files of the repository in tabs.
  await row('sites'); await row('main'); await row('content'); await row('_index.md')
  await page.waitForFunction(() => document.querySelector('.ed .bar .name')?.textContent.includes('content/_index.md'), { timeout: 30_000 })
  await row(`notes-${mark}.txt`)
  await page.waitForFunction((m) => document.querySelector('.ed .cm-content')?.textContent.includes(`brouillon ${m}`), { timeout: 30_000 }, mark)
  const tabs = () => page.evaluate(() => [...document.querySelectorAll('.ed .ftab')].map((t) => ({ name: t.querySelector('[role=tab]').textContent.trim(), on: t.classList.contains('on'), dirty: t.classList.contains('dirty') })))
  let ts = await tabs()
  check(ts.some((t) => t.name.startsWith('_index.md')) && ts.find((t) => t.on)?.name.startsWith(`notes-${mark}`), 'several files open as tabs, the last one opened in front', ts)
  await click(page, '.ed .ftab button[role=tab]', '_index.md')
  await page.waitForFunction(() => document.querySelector('.ed .bar .name')?.textContent.includes('content/_index.md') && !document.querySelector('.ed .cm-content')?.textContent.includes('brouillon'), { timeout: 15_000 })
  const indexText = await page.$eval('.ed .cm-content', (e) => e.textContent)
  check(indexText.length > 0, 'switching tabs shows that file\'s text', indexText.slice(0, 200))
  await page.click('.ed .cm-content')
  await page.keyboard.down('Control'); await page.keyboard.press('End'); await page.keyboard.up('Control')
  await page.keyboard.press('Enter'); await page.keyboard.type(`ligne ${mark}`)
  await page.waitForFunction(() => document.querySelector('.ed .ftab.on')?.classList.contains('dirty'), { timeout: 10_000 })
  ts = await tabs()
  check(ts.filter((t) => t.dirty).length === 1 && ts.find((t) => t.dirty).name.startsWith('_index.md'), 'the unsaved marker is per tab (only _index.md)', ts)
  await page.keyboard.down('Control'); await page.keyboard.press('s'); await page.keyboard.up('Control')
  await page.waitForFunction(() => !document.querySelector('.ed .ftab.on')?.classList.contains('dirty'), { timeout: 30_000 })
  check(await rowHas('_index.md', '.g.gM'), 'after a save, the tree marks the file « M » (modified)')
  check(await rowHas('content', '.gdot'), 'and its folder holds changes')
  await page.evaluate(() => { const t = document.querySelector('.ed .files'); t.scrollTop = t.scrollHeight; return new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok))) })
  await shot(page, '4c2-git-marks')
  // An unsaved line too: « Différences » compares the text on screen with HEAD.
  await page.keyboard.press('Enter'); await page.keyboard.type(`pas enregistrée ${mark}`)
  await page.waitForFunction(() => document.querySelector('.ed .ftab.on')?.classList.contains('dirty'), { timeout: 10_000 })
  await click(page, '.ed .bar button', 'Différences')
  await page.waitForSelector('.ed .diff .dhead', { timeout: 30_000 })
  const dv = await page.evaluate(() => ({ head: document.querySelector('.ed .diff .dhead').textContent.replace(/\s+/g, ' '), add: [...document.querySelectorAll('.ed .diff .dr.add .tx')].map((e) => e.textContent), del: document.querySelectorAll('.ed .diff .dr.del').length, hunks: document.querySelectorAll('.ed .diff .dr.hunk').length, cm: getComputedStyle(document.querySelector('.ed .cm')).display }))
  check(dv.add.includes(`ligne ${mark}`) && dv.add.includes(`pas enregistrée ${mark}`) && dv.hunks >= 1 && dv.cm === 'none', '« Différences »: the saved and the unsaved lines shown as added, in place of the editor', dv)
  check(/Comparé au dernier commit \(HEAD\), changements non enregistrés compris/.test(dv.head) && /\+[23] lignes ajoutées, −0 retirée\./.test(dv.head), 'the diff says what it compares, in French, with the counts', dv.head)
  await shot(page, '4d-diff')
  await click(page, '.ed .bar button', 'Éditeur')
  await page.waitForFunction(() => !document.querySelector('.ed .diff') && getComputedStyle(document.querySelector('.ed .cm')).display !== 'none', { timeout: 10_000 })
  check(await page.$eval('.ed .cm-content', (e, m) => e.textContent.includes(`pas enregistrée ${m}`), mark), 'back to the editor, the unsaved line still there')
  // A new file: everything added; a file outside any repository: said so.
  await click(page, '.ed .ftab button[role=tab]', `notes-${mark}`)
  await page.waitForFunction((m) => document.querySelector('.ed .cm-content')?.textContent.includes(`brouillon ${m}`), { timeout: 15_000 }, mark)
  await click(page, '.ed .bar button', 'Différences')
  await page.waitForSelector('.ed .diff .dhead', { timeout: 30_000 })
  const dn = await page.evaluate(() => ({ head: document.querySelector('.ed .diff .dhead').textContent.replace(/\s+/g, ' '), add: [...document.querySelectorAll('.ed .diff .dr.add .tx')].map((e) => e.textContent) }))
  check(/Nouveau fichier, pas encore dans un commit/.test(dn.head) && dn.add.length === 1 && dn.add[0] === `brouillon ${mark}`, 'a new file\'s differences: all its lines added', dn)
  await click(page, '.ed .ftab button[role=tab]', 'keep.txt')
  await page.waitForFunction(() => !document.querySelector('.ed .diff') && document.querySelector('.ed .bar .name')?.textContent.includes('keep.txt'), { timeout: 15_000 })
  await click(page, '.ed .bar button', 'Différences')
  await page.waitForSelector('.ed .diff .dhead', { timeout: 30_000 })
  check(/pas dans un dépôt git/.test(await page.$eval('.ed .diff .dhead', (e) => e.textContent)), 'outside a repository: « pas dans un dépôt git »')
  await click(page, '.ed .bar button', 'Éditeur')
  // Closing the unsaved tab asks first; accepted, the tab goes and the disk keeps the saved text.
  const nd3 = dialogs.length
  await page.evaluate(() => [...document.querySelectorAll('.ed .ftab')].find((t) => t.textContent.includes('_index.md')).querySelector('.x').click())
  await page.waitForFunction(() => ![...document.querySelectorAll('.ed .ftab')].some((t) => t.textContent.includes('_index.md')), { timeout: 10_000 })
  check(dialogs.slice(nd3).some((d) => d.includes('pas enregistrés') && d.includes('_index.md')), 'closing an unsaved tab asks first', dialogs.slice(nd3))
  r = await git('cat sites/main/content/_index.md')
  check(r.out.includes(`ligne ${mark}`) && !r.out.includes(`pas enregistrée ${mark}`), 'the closed tab\'s unsaved line was not written', r.out.slice(-300))
  await page.evaluate((m) => [...document.querySelectorAll('.ed .ftab')].find((t) => t.textContent.includes(`notes-${m}`))?.querySelector('.x').click(), mark)
  r = await git(`git checkout -q -- . && rm -f notes-${mark}.txt && git status --porcelain`)
  check(r.code === 0 && r.out.trim() === '', 'the repository put back as it was', r)
  await click(page, '.ed .bar button', '↻ Liste')
  check(await page.waitForFunction(() => !document.querySelector('.ed .files .g') && !document.querySelector('.ed .files .gdot'), { timeout: 15_000 }).then(() => true, () => false), 'after « ↻ Liste », no more git marks in the tree')
  await shot(page, '4e-git-clean')
  await click(page, '.drawer .tabs button', 'Terminal')

  const main0 = head('main')
  r = await git(`git branch --show-current && printf '\\nTest navigateur ${mark}.\\n' >> sites/main/content/_index.md && git commit -qam 'Test: une ligne' && git push && git rev-parse HEAD`)
  const good = r.out.trim().split('\n').pop()
  check(r.code === 0 && r.out.startsWith(branch) && head(branch) === good, `git push to ${branch}: accepted (the site builds), mcp-git has the commit`, r)
  r = await git(`git switch -q main && echo x >> README.md && git commit -qam 'Test: main' && git push origin main`)
  check(r.code !== 0 && /protected/.test(r.out) && head('main') === main0, 'git push to main: refused (protected), main unchanged', r)
  log('  main:', remote(r.out))
  r = await git(`git reset -q --hard origin/main && git switch -q -c wagu/other-${mark} && git push origin wagu/other-${mark}`)
  check(r.code !== 0 && /not created here/.test(r.out) && !head(`wagu/other-${mark}`), 'git push of a new branch: refused (proposals start with proposal_start)', r)
  log('  new branch:', remote(r.out))
  r = await git(`git switch -q '${branch}' && printf '{{ .Broken ' > sites/main/layouts/home.html && git commit -qam 'Test: site cassé' && git push`)
  check(r.code !== 0 && !/not created here|protected/.test(r.out) && /hugo|build|template|layout/i.test(r.out) && head(branch) === good, `git push of a broken site to ${branch}: refused with Hugo's reason, the branch unchanged`, r)
  log('  broken:', remote(r.out))
  await shot(page, '5-git')

  // ---------- a second tab: a temporary machine ----------
  const p2 = await newPage()
  await p2.goto(ORIGIN + '/', { waitUntil: 'networkidle2' })
  if (await p2.$eval('.drawer', (d) => d.hidden).catch(() => true)) await p2.click('button.term')
  const f2 = await ready(p2, 'second tab')
  const st2 = await state(p2)
  r = await sh(f2, 'test -e ~/work/notes/keep.txt && echo there || echo absent')
  check(/temporaire/i.test(st2), 'a second tab runs a temporary machine, and says so', st2)
  await shot(p2, '6-second-tab')
  await p2.close()
  await sleep(2000)

  // ---------- Réinitialiser ----------
  await page.bringToFront()
  const nd2 = dialogs.length
  await click(page, '.drawer .bar button', 'Réinitialiser')
  await sleep(1000)
  check(dialogs.slice(nd2).some((d) => d.includes('Réinitialiser la machine')), '"Réinitialiser" asks first', dialogs.slice(nd2))
  f = await ready(page, 'boot after "Réinitialiser"')
  r = await sh(f, 'ls -A ~/work; test -e /usr/local/bin/wgd-mark && echo root-mark-left || echo root-clean; nproc')
  check(!r.out.includes('notes') && !r.out.includes('workspace') && r.out.includes('root-clean'), 'after "Réinitialiser": ~/work empty, root changes gone', r)
  check(/\n1\n?$/.test(r.out) || r.out.trim().endsWith('1'), 'after "Réinitialiser": the size settings are still applied (1 CPU)', r)
  const screen2 = await f.$eval('#term', (e) => e.textContent)
  check(!screen2.includes('page rechargée'), "after \"Réinitialiser\": the terminal's old screen is gone", screen2.slice(-200))
  await shot(page, '7-reset')
  // And kept again from there: a reload after the reset still has a new file.
  await sh(f, `echo again-${mark} > ~/work/again.txt && sync`)
  await sleep(4000)
  await page.reload({ waitUntil: 'networkidle2' })
  f = await ready(page, 'boot after the reset and a reload')
  r = await sh(f, 'cat ~/work/again.txt')
  check(r.out.includes(`again-${mark}`), 'after "Réinitialiser", files are kept across a reload again', r)
} catch (e) {
  check(false, 'run', e?.stack ?? String(e))
} finally {
  await browser.close().catch(() => {})
  proxy.close()
  rmSync(profile, { recursive: true, force: true })
}
log(`passed=${pass} failed=${fail}`)
process.exit(fail ? 1 : 0)
