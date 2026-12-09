// The code workspace in IronClaw's WebUI, through the gateway, in headless Chromium.
// env: CHROMIUM, PUPPETEER (ESM entry), BASE_URL, BASIC_AUTH=user:password, OUT (screenshots dir)
const { default: puppeteer } = await import(process.env.PUPPETEER)
const base = process.env.BASE_URL
const [username, ...rest] = process.env.BASIC_AUTH.split(':')
const out = process.env.OUT ?? '.'
const t0 = Date.now()
const ts = () => `${((Date.now() - t0) / 1000).toFixed(1)}s`
const log = (...a) => console.log(ts(), ...a)

const browser = await puppeteer.launch({
  executablePath: process.env.CHROMIUM, headless: true,
  args: ['--no-sandbox', '--window-size=1280,900'], protocolTimeout: 600_000,
  defaultViewport: { width: 1280, height: 900 }
})
const errors = []
let pass = 0, fail = 0
const check = (ok, what) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what) }
try {
  const page = await browser.newPage()
  await page.authenticate({ username, password: rest.join(':') })
  page.on('pageerror', (e) => errors.push('pageerror: ' + e))
  page.on('console', (m) => {
    const t = m.text()
    if (/wgd-vm|Content Security|Refused/.test(t)) console.log('   console:', m.type(), t.slice(0, 300))
    if (m.type() === 'error' && !/^\[(host|net)\] /.test(t)) errors.push(t.slice(0, 300))
  })
  await page.goto(base, { waitUntil: 'networkidle2' })
  check(await page.evaluate(() => crossOriginIsolated), 'WebUI page cross-origin isolated')
  check(await page.$('#wgd-vm-btn') != null, 'Terminal button injected')
  check(await page.evaluate(() => sessionStorage.getItem('ironclaw_token')?.startsWith('wgk_')), 'WebUI still signed in (boot.js)')
  await page.click('#wgd-vm-btn')
  const handle = await page.waitForSelector('#wgd-vm-drawer iframe')
  const frame = await handle.contentFrame()
  await frame.waitForFunction(() => window.wgdVm || /n'a pas démarré/.test(document.getElementById('status')?.textContent ?? ''), { timeout: 300_000, polling: 500 })
  const status = await frame.$eval('#status', (e) => e.textContent)
  log('status:', status)
  check(await frame.evaluate(() => !!window.wgdVm), 'VM booted in the WebUI')
  if (await frame.evaluate(() => !!window.wgdVm)) {
    // wgdVm.exec gives "exit N\n<output>" (what vm_exec returns): split it back.
    const exec = async (c, o) => {
      const s = await frame.evaluate((c, o) => window.wgdVm.exec(c, o), c, o ?? {})
      const nl = s.indexOf('\n')
      return { exitCode: Number(s.slice(5, nl)), output: s.slice(nl + 1) }
    }
    let r = await exec('id -un; uname -m; cat /etc/alpine-release; git --version; hugo version | cut -c1-30')
    log('exec:', JSON.stringify(r.output))
    check(/user\naarch64/.test(r.output), 'exec as user on aarch64')
    const tc = Date.now()
    r = await exec('cd /tmp && git clone -q --depth 1 https://github.com/BurntSushi/ripgrep rg && git -C rg ls-files | wc -l', { timeoutMs: 180_000 })
    log('clone:', JSON.stringify(r.output.trim()), `${((Date.now() - tc) / 1000).toFixed(1)}s`)
    check(r.exitCode === 0 && Number(r.output.trim()) > 100, 'git clone through WISP (gateway)')
    r = await exec('cd /tmp/rg && git checkout -q -b t && echo x >> README.md && git -c user.name=t -c user.email=t@t commit -qam t && git log --oneline -1 | cut -c9-')
    check(r.exitCode === 0 && /t$/.test(r.output.trim()), 'edit + commit')
    r = await exec('getent hosts 10.0.0.1 >/dev/null; timeout 8 git ls-remote http://172.30.2.12:3000/ 2>&1 | head -2', { timeoutMs: 20_000 })
    log('private egress:', JSON.stringify(r.output.trim().slice(0, 160)))
    check(r.exitCode !== 0 || !/refs\//.test(r.output), 'egress to the stack network refused')
    // The terminal: typed keys reach a shell.
    await frame.click('#term')
    await page.keyboard.type('echo TERM-$(whoami) > /tmp/term.out\n')
    let t = ''
    for (let i = 0; i < 20 && !/TERM-user/.test(t); i++) { await new Promise((s) => setTimeout(s, 500)); t = (await exec('cat /tmp/term.out 2>/dev/null')).output }
    check(/TERM-user/.test(t), 'terminal input reaches the shell')
    await page.screenshot({ path: `${out}/webui-vm.png` })
  }
  check(errors.length === 0, `no page errors${errors.length ? ': ' + JSON.stringify(errors.slice(0, 5)) : ''}`)
} finally {
  await browser.close()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)
