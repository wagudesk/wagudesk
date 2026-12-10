// The code workspace's operations (agent/vm-web/ops.js: what the VM runs
// for vm_read, vm_write, vm_put, vm_get, vm_exec_background, vm_job and the
// page's editor), against a local bash standing in for unkernel's kernel:
// the same scripts, positional arguments and stdin. Binary safety, size
// limits, background jobs (timeout, filter, stop).
// Run: nix shell nixpkgs#nodejs -c node tests/vm-ops.mjs
import { spawn } from 'node:child_process'
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { randomBytes } from 'node:crypto'
import { createOps, MAX_FILE, toBase64, fromBase64 } from '../agent/vm-web/ops.js'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(typeof detail === 'string' ? detail : JSON.stringify(detail)).slice(0, 1200)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const fails = async (p) => { try { await p; return null } catch (e) { return e.message } }

const home = mkdtempSync(join(tmpdir(), 'wgd-vm-ops-'))
mkdirSync(join(home, 'work'))

// unkernel's kernel.exec, locally: bash, the caller's env (with this PATH), stdin, bytes or text.
const kernel = {
  exec(bin, args, o) {
    return new Promise((resolve, reject) => {
      const p = spawn('bash', args, { cwd: o.cwd, env: { ...o.env, PATH: process.env.PATH }, signal: o.signal })
      const out = [], err = []
      p.stdout.on('data', (d) => out.push(d))
      p.stderr.on('data', (d) => err.push(d))
      p.on('error', reject)
      p.on('close', (code, sig) => {
        const so = Buffer.concat(out), se = Buffer.concat(err)
        const bytes = (b) => new Uint8Array(b.buffer, b.byteOffset, b.length)
        resolve(o.encoding === 'buffer'
          ? { stdout: bytes(so), stderr: bytes(se), exitCode: code, signal: sig ? 15 : null }
          : { stdout: so.toString('utf8'), stderr: se.toString('utf8'), exitCode: code, signal: sig ? 15 : null })
      })
      p.stdin.on('error', () => {})
      p.stdin.end(o.input ? Buffer.from(o.input) : undefined)
    })
  },
}
const { ops, WORK } = createOps({ home })

try {
  // Text files.
  let r = await ops.write(kernel, { path: 'a/b.txt', content: 'é\nligne 2\n' })
  check(/written: a\/b.txt \(11 bytes\)/.test(r) && readFileSync(join(WORK, 'a/b.txt'), 'utf8') === 'é\nligne 2\n', 'write: parents made, UTF-8 bytes counted', r)
  check(await ops.read(kernel, { path: 'a/b.txt' }) === 'é\nligne 2\n', 'read: the text back')
  check(/no such file/.test(await fails(ops.read(kernel, { path: 'nope' }))), 'read: missing file')
  writeFileSync(join(WORK, 'big.txt'), 'x'.repeat(300 * 1024))
  check(/too big: 307200 bytes \(max 262144\): read parts/.test(await fails(ops.read(kernel, { path: 'big.txt' }))), 'read: over 256 KiB refused, with a hint')
  const odd = 'we ird $(touch pwned) `x` \'q\'.txt'
  await ops.write(kernel, { path: odd, content: 'ok' })
  check(existsSync(join(WORK, odd)) && !existsSync(join(WORK, 'pwned')), 'paths are arguments, never shell')
  r = await ops.replace(kernel, { path: 'a/b.txt', old: 'ligne 2', new: 'deux' })
  check(readFileSync(join(WORK, 'a/b.txt'), 'utf8') === 'é\ndeux\n', 'replace: once', r)

  // Binary: put, then get the same bytes back.
  const bin = new Uint8Array(randomBytes(300_000))
  bin[0] = 0; bin[1] = 0xff; bin[2] = 0x0a; bin[3] = 0x0d
  r = await ops.put(kernel, { path: 'in/blob.bin', data: toBase64(bin) })
  check(r === 'written: in/blob.bin (300000 bytes)' && Buffer.compare(readFileSync(join(WORK, 'in/blob.bin')), Buffer.from(bin)) === 0, 'put: binary bytes intact (NUL, 0xff, CR, LF)', r)
  r = await ops.get(kernel, { path: 'in/blob.bin' })
  check(r.size === 300000 && Buffer.compare(Buffer.from(fromBase64(r.data)), Buffer.from(bin)) === 0, 'get: the same bytes back, base64', r.size)
  check(/too big/.test(await fails(ops.put(kernel, { path: 'x', data: toBase64(new Uint8Array(MAX_FILE + 1)) }))), 'put: over 16 MiB refused')
  writeFileSync(join(WORK, 'huge.bin'), Buffer.alloc(MAX_FILE + 1))
  check(/too big: 16777217 bytes \(max 16777216\)/.test(await fails(ops.get(kernel, { path: 'huge.bin' }))), 'get: over 16 MiB refused before reading')
  check(/not a regular file/.test(await fails(ops.get(kernel, { path: 'in' }))), 'get: a folder refused')
  check(/^written: empty \(0 bytes\)$/.test(await ops.put(kernel, { path: 'empty', data: '' })), 'put: an empty file')

  // The editor's listing and opening.
  const ls = await ops.ls(kernel, { path: WORK })
  check(ls[0]?.dir && ls.some((e) => e.name === 'a' && e.dir) && ls.some((e) => e.name === odd && !e.dir && e.size === 2), 'ls: folders first, names with spaces and quotes, sizes', ls)
  check(/not a UTF-8 text file|not a text file/.test(await fails(ops.open(kernel, { path: 'in/blob.bin' }))), 'open: a binary file refused')
  check(await ops.open(kernel, { path: 'a/b.txt' }) === 'é\ndeux\n', 'open: text')

  // Background jobs.
  r = await ops.bg(kernel, { id: 'j1', description: 'compter', command: 'for i in 1 2 3 4 5; do echo "line $i"; echo "ERROR $i" >&2; done; sleep 0.3; echo fin', timeoutS: 30 })
  check(/job j1 started \(timeout 30 s\), output in .*\.wgd\/jobs\/j1\/out.log/.test(r), 'bg: started at once', r)
  r = await ops.job(kernel, { id: 'j1' })
  check(/state: running for/.test(r), 'job: running', r)
  await sleep(800)
  r = await ops.job(kernel, { id: 'j1', lines: 3 })
  check(/state: finished: exit 0/.test(r) && /11 lines; the last 3 below/.test(r) && /ERROR 5\nfin\n?$/.test(r), 'job: finished, exit code, last lines (stdout and stderr)', r)
  r = await ops.job(kernel, { id: 'j1', filter: '^ERROR [24]' })
  check(/2 matching/.test(r) && /ERROR 2\nERROR 4/.test(r) && !/line 1/.test(r), 'job: filter given at check time: only matching lines', r)
  r = await ops.bg(kernel, { id: 'j2', description: 'filtré', command: 'seq 1 30', outpath: 'logs/seq.txt', filter: '^2[0-9]$', timeoutS: 30 })
  await sleep(400)
  r = await ops.job(kernel, { id: 'j2' })
  check(/output: .*work\/logs\/seq.txt \(30 lines, 10 matching/.test(r) && /^20$/m.test(r) && !/^19$/m.test(r) && existsSync(join(WORK, 'logs/seq.txt')), 'bg: outpath under ~/work, filter kept from the start', r)
  check(/not a valid regular expression/.test(await fails(ops.bg(kernel, { id: 'j3', description: 'x', command: 'true', filter: '(' }))), 'bg: a bad filter refused before starting')
  await ops.bg(kernel, { id: 'j4', description: 'trop long', command: 'echo debut; sleep 30', timeoutS: 1 })
  await sleep(2000)
  r = await ops.job(kernel, { id: 'j4' })
  check(/state: timed out after [12] s/.test(r) && /debut/.test(r), 'job: timeout stops it', r)
  await ops.bg(kernel, { id: 'j5', description: 'à arrêter', command: 'sleep 30; echo jamais', timeoutS: 60 })
  await sleep(300)
  r = await ops.job(kernel, { id: 'j5', stop: true })
  check(/state: stopped by request/.test(r), 'job: stop', r)
  r = await ops.job(kernel, {})
  check(/^j5  stopped/m.test(r) && /^j1  finished: exit 0 .*compter$/m.test(r), 'job without id: the list, newest first', r)
  check(/no such job/.test(await fails(ops.job(kernel, { id: 'zz' }))), 'job: unknown id')
  check(/bad job id/.test(await fails(ops.job(kernel, { id: '../x' }))), 'job: id checked')
  // Exec still works, and is cut when long.
  r = await ops.exec(kernel, { command: 'seq 1 20000' })
  check(r.startsWith('exit 0\n1\n') && /characters cut/.test(r), 'exec: long output cut in the middle', r.length)
} catch (e) {
  check(false, 'exception', e.stack)
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)
