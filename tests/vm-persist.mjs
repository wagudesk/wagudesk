// Code workspace kept in the browser (mcp/vm/web): files across a reload
// (OPFS disk), the machine started again and the drawer shown again, the
// terminal's screen restored, the base image served from Cache Storage
// (sw.js) after the first boot, the drawer's height (drag, kept), and the
// "Réinitialiser" button (files gone). Local stack with the module `code` on.
// env: CHROMIUM, BASE_URL (gateway), BASIC_AUTH (login:password),
//      GATEWAY_LOG_CMD (optional: prints the gateway's access log, to count
//      the image's reads from the network)
import puppeteer from 'puppeteer-core'
import { execSync } from 'node:child_process'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 600)}`) }
const [user, pass_] = process.env.BASIC_AUTH.split(':')
const imageReads = () => process.env.GATEWAY_LOG_CMD ? execSync(process.env.GATEWAY_LOG_CMD, { encoding: 'utf8', maxBuffer: 64 << 20 }).split('\n').filter((l) => l.includes('alpine-dev.erofs') && !l.includes('"HEAD"')).length : null

const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
const page = await browser.newPage()
await page.setViewport({ width: 1280, height: 900 })
await page.authenticate({ username: user, password: pass_ })
page.on('dialog', (d) => void d.accept())

const ready = async (what) => {
  await page.waitForFunction(() => document.getElementById('wgd-vm-btn')?.dataset.state === 'ready' || document.getElementById('wgd-vm-btn')?.dataset.state === 'error', { timeout: 240_000 })
  const st = await page.$eval('#wgd-vm-bar .wgd-state', (e) => e.textContent)
  check(/Machine prête/.test(st) && /gardés/.test(st), `${what}: machine ready, files kept`, st)
}
const exec = (cmd) => page.evaluate(async (c) => {
  const w = document.querySelector('#wgd-vm-drawer iframe').contentWindow
  for (let i = 0; i < 100 && !w.wgdVm; i++) await new Promise((r) => setTimeout(r, 100))
  return w.wgdVm.exec(c)
}, cmd)
const inFrame = (fn) => page.evaluate(`(async () => { const w = document.querySelector('#wgd-vm-drawer iframe').contentWindow; return (${fn})(w) })()`)

try {
  await page.goto(process.env.BASE_URL, { waitUntil: 'networkidle2' })
  await page.waitForSelector('#wgd-vm-btn')
  await page.evaluate(() => sessionStorage.removeItem('wgd-vm-ui'))
  await page.click('#wgd-vm-btn')
  await ready('first boot')
  const mark = `kept-${Date.now()}`
  let r = await exec(`echo ${mark} > ~/work/p.txt && cat ~/work/p.txt`)
  check(r.includes(mark), 'a file written', r)
  await exec('sync')

  // The image goes to Cache Storage a few seconds after the boot.
  let cached = false
  for (let i = 0; i < 60 && !cached; i++) {
    cached = await inFrame(`async (w) => { const c = await w.caches.open('wgd-vm-image'); return (await c.keys()).some((k) => /alpine-dev\\.erofs\\?v=/.test(k.url)) }`)
    if (!cached) await new Promise((r) => setTimeout(r, 1000))
  }
  check(cached, 'base image kept in Cache Storage')
  check(await inFrame('async (w) => !!w.navigator.serviceWorker.controller'), 'frame controlled by sw.js')

  // Height: drag the top edge up by 120 px.
  const h0 = await page.$eval('#wgd-vm-drawer', (d) => d.getBoundingClientRect().height)
  const g = await page.$eval('#wgd-vm-grip', (e) => { const b = e.getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 } })
  await page.mouse.move(g.x, g.y); await page.mouse.down(); await page.mouse.move(g.x, g.y - 60, { steps: 5 }); await page.mouse.move(g.x, g.y - 120, { steps: 5 }); await page.mouse.up()
  const h1 = await page.$eval('#wgd-vm-drawer', (d) => d.getBoundingClientRect().height)
  check(Math.abs(h1 - h0 - 120) <= 3, `drawer taller by drag (${h0} -> ${h1})`)
  check(Number(await page.evaluate(() => localStorage.getItem('wgd-vm-height'))) === Math.round(h1), 'height kept in localStorage')

  // Reload: the machine starts again, the drawer is shown, the file is there.
  const before = imageReads()
  await page.reload({ waitUntil: 'networkidle2' })
  await page.waitForSelector('#wgd-vm-drawer iframe', { timeout: 30_000 })
  check(await page.$eval('#wgd-vm-drawer', (d) => !d.hidden), 'after reload: drawer shown again')
  const h2 = await page.$eval('#wgd-vm-drawer', (d) => d.getBoundingClientRect().height)
  check(Math.abs(h2 - h1) <= 1, `after reload: same height (${h2})`)
  await ready('after reload')
  r = await exec('cat ~/work/p.txt')
  check(r.includes(mark), 'after reload: the file is there', r)
  const screen = await inFrame(`async (w) => w.document.querySelector('.xterm-rows')?.textContent ?? ''`)
  check(/page rechargée/.test(screen), 'after reload: terminal screen restored, with a separator', screen.slice(0, 300))
  const after = imageReads()
  if (before != null) check(after === before, `after reload: no image read from the network (${before} -> ${after})`)

  // Reset: the files are gone, the machine is ready again.
  await page.click('#wgd-vm-bar .wgd-reset')
  await page.waitForFunction(() => document.getElementById('wgd-vm-btn')?.dataset.state !== 'ready', { timeout: 30_000 }).catch(() => {})
  await ready('after reset')
  r = await exec('test -e ~/work/p.txt && echo still-there || echo gone')
  check(/gone/.test(r), 'after reset: the file is gone', r)
  const screen2 = await inFrame(`async (w) => w.document.querySelector('.xterm-rows')?.textContent ?? ''`)
  check(!/page rechargée/.test(screen2), 'after reset: terminal screen cleared', screen2.slice(0, 200))
} finally {
  await browser.close()
}
console.log(`\n${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)
