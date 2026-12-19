// The code workspace's file and command operations, on a kernel (unkernel's,
// in frame.js; a local bash in tests/vm-ops.mjs). No DOM here.
//
// Every path and argument is a bash positional parameter, never pasted into
// a script; file contents go on stdin and come back as bytes (binary safe).
// Binary data crosses the bridge as base64 (JSON text frames).

export const MAX_READ = 256 * 1024 // vm_read: text for the model
export const MAX_EDIT = 2 * 1024 * 1024 // the page's editor
export const MAX_FILE = 16 * 1024 * 1024 // vm_put, vm_get (agent/src/vm FILE_MAX)
export const MAX_OUTPUT = 30_000
const BASH = '/bin/bash'
const PATH = '/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin'

export const cut = (s) => s.length <= MAX_OUTPUT ? s : s.slice(0, MAX_OUTPUT / 2) + `\n[... ${s.length - MAX_OUTPUT} characters cut ...]\n` + s.slice(-MAX_OUTPUT / 2)

export function toBase64(bytes) {
  if (typeof bytes.toBase64 === 'function') return bytes.toBase64()
  let s = ''
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000))
  return btoa(s)
}

export function fromBase64(b64) {
  if (typeof Uint8Array.fromBase64 === 'function') return Uint8Array.fromBase64(b64)
  const s = atob(b64)
  const out = new Uint8Array(s.length)
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i)
  return out
}

/** A file that must exist, be regular and at most $2 bytes; then its bytes on stdout. */
const READ = `f=$1
[ -e "$f" ] || { echo "no such file: $f" >&2; exit 2; }
[ -f "$f" ] || { echo "not a regular file: $f" >&2; exit 2; }
s=$(stat -c %s -- "$f")
[ "$s" -le "$2" ] || { echo "too big: $s bytes (max $2)$3" >&2; exit 3; }
cat -- "$f"`
const WRITE = 'mkdir -p -- "$(dirname -- "$1")" && cat > "$1" && wc -c < "$1"'

// Background jobs: ~/.wgd/jobs/<id>/ (description, command, out, filter,
// timeout, start, pid; end and exit once finished). setsid and every fd
// redirected: the call returns at once, the job lives on (until the
// machine stops: running programs do not survive a reload).
const BG = `id=$1 desc=$2 cmd=$3 out=$4 t=$5 re=$6
d=$HOME/.wgd/jobs/$id
if [ -n "$re" ]; then printf '' | grep -E -- "$re" >/dev/null 2>&1; [ $? -le 1 ] || { echo "filter: not a valid regular expression (grep -E): $re" >&2; exit 2; }; fi
[ -n "$out" ] || out=$d/out.log
case $out in /*) ;; *) out=$PWD/$out ;; esac
mkdir -p -- "$d" "$(dirname -- "$out")" || exit 2
: > "$out" || exit 2
printf '%s' "$desc" > "$d/description"; printf '%s' "$cmd" > "$d/command"; printf '%s' "$out" > "$d/out"
printf '%s' "$re" > "$d/filter"; printf '%s' "$t" > "$d/timeout"; date +%s > "$d/start"; printf '%s' "$PWD" > "$d/cwd"
setsid sh -c 'setsid timeout -s TERM "$1" bash -c "$2" > "$3" 2>&1 < /dev/null & c=$!; echo $c > "$4/pid"; wait $c; e=$?; kill -TERM -- "-$c" 2>/dev/null; date +%s > "$4/end"; echo $e > "$4/exit"' job "$t" "$cmd" "$out" "$d" > /dev/null 2>&1 < /dev/null &
echo $! > "$d/wpid"
echo "job $id started (timeout $t s), output in $out"`

const JOB = `id=$1 n=$2 re=$3 stop=$4
root=$HOME/.wgd/jobs
st() {
  j=$1; s=$(cat "$j/start" 2>/dev/null || echo 0)
  if [ -f "$j/exit" ]; then
    e=$(cat "$j/exit"); el=$(( $(cat "$j/end") - s )); t=$(cat "$j/timeout")
    if [ -f "$j/stopped" ]; then echo "stopped by request after $el s"
    elif [ "$e" = 124 ] || { [ "$e" -ge 128 ] && [ "$el" -ge "$t" ]; }; then echo "timed out after $el s (stopped)"
    else echo "finished: exit $e after $el s"; fi
  elif kill -0 "$(cat "$j/wpid" 2>/dev/null)" 2>/dev/null; then echo "running for $(( $(date +%s) - s )) s"
  else echo "gone (the machine restarted: running programs do not survive a reload)"; fi
}
if [ -z "$id" ]; then
  [ -d "$root" ] || { echo "no background jobs"; exit 0; }
  found=
  for j in $(ls -t "$root" 2>/dev/null | head -n 20); do
    found=1; printf '%s  %s  %s\\n' "$j" "$(st "$root/$j")" "$(cat "$root/$j/description")"
  done
  [ -n "$found" ] || echo "no background jobs"
  exit 0
fi
j=$root/$id
[ -d "$j" ] || { echo "no such job: $id (vm_job without id lists them)" >&2; exit 2; }
if [ "$stop" = 1 ] && [ ! -f "$j/exit" ]; then
  p=$(cat "$j/pid" 2>/dev/null); : > "$j/stopped"
  [ -n "$p" ] && { kill -TERM -- "-$p" 2>/dev/null || kill -TERM "$p" 2>/dev/null; }
  i=0; while [ ! -f "$j/exit" ] && [ $i -lt 20 ]; do sleep 0.1; i=$((i+1)); done
fi
out=$(cat "$j/out"); [ -n "$re" ] || re=$(cat "$j/filter")
echo "job $id: $(cat "$j/description")"
echo "state: $(st "$j")"
total=$(wc -l < "$out" 2>/dev/null || echo 0)
if [ -n "$re" ]; then
  m=$(grep -cE -- "$re" "$out" 2>/dev/null); m=\${m:-0}
  echo "output: $out ($total lines, $m matching /$re/; the last $n of them below)"
  echo ---
  grep -E -- "$re" "$out" | tail -n "$n"
else
  echo "output: $out ($total lines; the last $n below)"
  echo ---
  tail -n "$n" -- "$out"
fi`

// The editor's listing: one line per entry, "type/size/name" (a name has no
// slash; stat's %F has none either).
const LS = `cd -- "$1" || exit 2
for f in * .[!.]* ..?*; do [ -e "$f" ] || [ -L "$f" ] || continue; stat -c '%F/%s/%n' -- "$f"; done`

// OpenSSL's ARM-accelerated code computes wrong results on the emulated
// aarch64 (unkernel): signatures fail to verify (apk: « BAD signature »,
// « package integrity error »; seen 2026-12-19 on the server's machines).
// Its portable code is used instead: in every command's environment, for
// login shells, and through `sudo` (the image's is doas-sudo-shim: doas
// resets the environment, so a later doas rule sets it again; the last
// matching rule wins, and wgd-*.conf sorts after the image's kw-user.conf).
// SYSTEM_SETUP runs as root at each boot.
const OPENSSL = { OPENSSL_armcap: '0' }
export const SYSTEM_SETUP =
  "printf '%s\\n' 'export OPENSSL_armcap=0' > /etc/profile.d/wgd-openssl.sh; " +
  "if [ -d /etc/doas.d ]; then printf '%s\\n' 'permit nopass setenv { OPENSSL_armcap=0 } user' > /etc/doas.d/wgd-openssl.conf && chmod 400 /etc/doas.d/wgd-openssl.conf; fi; true"

export function createOps({ home = '/home/user' } = {}) {
  const WORK = `${home}/work`
  const AS_USER = { user: 'user', env: { PATH, HOME: home, TERM: 'xterm-256color', LANG: 'C.UTF-8', ...OPENSSL } }
  const AS_ROOT = { user: 'root', env: { PATH, HOME: '/root', ...OPENSSL } }

  /** A bash script with positional arguments. input: a string or bytes; binary: stdout as bytes. */
  async function run(kernel, script, args = [], { as = AS_USER, cwd, input, timeoutMs = 120_000, merge = false, binary = false } = {}) {
    const abort = new AbortController()
    const timer = setTimeout(() => abort.abort(), timeoutMs)
    try {
      const stdin = input == null ? {} : { input: typeof input === 'string' ? new TextEncoder().encode(input) : input }
      const r = await kernel.exec(BASH, ['-c', (merge ? 'exec 2>&1\n' : '') + script, 'bash', ...args],
        { ...as, cwd: cwd ?? WORK, signal: abort.signal, ...stdin, ...(binary ? { encoding: 'buffer', maxBuffer: MAX_FILE + 1024 } : {}) })
      const err = binary ? new TextDecoder().decode(r.stderr ?? new Uint8Array()) : r.stderr ?? ''
      return { code: r.exitCode ?? 128 + (r.signal ?? 0), out: r.stdout ?? (binary ? new Uint8Array() : ''), err }
    } catch (e) {
      if (abort.signal.aborted) throw new Error(`stopped after ${timeoutMs / 1000} s (timeout)`)
      throw e
    } finally {
      clearTimeout(timer)
    }
  }

  async function readText(kernel, path, max = MAX_READ, hint = ': read parts with vm_exec (sed -n, head, rg)') {
    const r = await run(kernel, READ, [path, String(max), hint])
    if (r.code !== 0) throw new Error(r.err.trim() || `read failed (${r.code})`)
    return r.out
  }

  async function writeBytes(kernel, path, content) {
    // Nothing to write: no stdin at all (an empty one never reaches its end in the VM, cat would wait).
    const empty = content == null || content.length === 0
    const r = empty ? await run(kernel, 'mkdir -p -- "$(dirname -- "$1")" && : > "$1" && echo 0', [path]) : await run(kernel, WRITE, [path], { input: content })
    if (r.code !== 0) throw new Error(r.err.trim() || `write failed (${r.code})`)
    return Number(r.out.trim())
  }

  const ops = {
    async exec(kernel, { command, cwd, timeoutMs }) {
      const r = await run(kernel, command, [], { cwd: cwd || WORK, timeoutMs: timeoutMs ?? 120_000, merge: true })
      return `exit ${r.code}\n${cut(r.out)}`
    },
    async read(kernel, { path }) {
      return readText(kernel, path)
    },
    async write(kernel, { path, content }) {
      return `written: ${path} (${await writeBytes(kernel, path, content)} bytes)`
    },
    async replace(kernel, { path, old, new: next }) {
      if (!old) throw new Error('`old` is empty')
      const body = await readText(kernel, path)
      const n = body.split(old).length - 1
      if (n === 0) throw new Error(`passage not found in ${path}: copy it exactly from vm_read`)
      if (n > 1) throw new Error(`passage found ${n} times in ${path}: include more surrounding text so it appears once`)
      const at = body.indexOf(old)
      await writeBytes(kernel, path, body.slice(0, at) + next + body.slice(at + old.length))
      return `replaced in ${path}`
    },
    /** Bytes (base64) into a file. */
    async put(kernel, { path, data }) {
      const bytes = fromBase64(data ?? '')
      if (bytes.length > MAX_FILE) throw new Error(`too big: ${bytes.length} bytes (max ${MAX_FILE})`)
      const n = await writeBytes(kernel, path, bytes)
      if (n !== bytes.length) throw new Error(`written ${n} bytes of ${bytes.length}: disk full?`)
      return `written: ${path} (${n} bytes)`
    },
    /** A file's bytes (base64), at most MAX_FILE. */
    async get(kernel, { path }) {
      const r = await run(kernel, READ, [path, String(MAX_FILE), ''], { binary: true, timeoutMs: 300_000 })
      if (r.code !== 0) throw new Error(r.err.trim() || `read failed (${r.code})`)
      return { size: r.out.length, data: toBase64(r.out) }
    },
    async bg(kernel, { id, description, command, outpath, timeoutS, filter, cwd }) {
      if (!/^[a-z0-9-]{1,40}$/.test(id ?? '')) throw new Error('bad job id')
      const r = await run(kernel, BG, [id, description ?? '', command, outpath ?? '', String(timeoutS ?? 300), filter ?? ''], { cwd: cwd || WORK, merge: true, timeoutMs: 30_000 })
      if (r.code !== 0) throw new Error(r.out.trim() || `could not start the job (${r.code})`)
      return r.out.trim()
    },
    async job(kernel, { id, lines, filter, stop }) {
      if (id && !/^[a-z0-9-]{1,40}$/.test(id)) throw new Error('bad job id')
      const n = Math.min(Math.max(Number(lines) || 40, 1), 500)
      const r = await run(kernel, JOB, [id ?? '', String(n), filter ?? '', stop ? '1' : ''], { merge: true, timeoutMs: 30_000 })
      if (r.code !== 0) throw new Error(r.out.trim() || `job: failed (${r.code})`)
      return cut(r.out)
    },
    // The page's editor (Editor.svelte), not the assistant.
    async ls(kernel, { path }) {
      const r = await run(kernel, LS, [path || WORK])
      if (r.code !== 0) throw new Error(r.err.trim() || `cannot list ${path}`)
      return r.out.split('\n').filter(Boolean).map((l) => {
        const [type, size, ...name] = l.split('/')
        return { name: name.join('/'), dir: type === 'directory', link: type === 'symbolic link', size: Number(size) }
      }).sort((a, b) => (b.dir - a.dir) || a.name.localeCompare(b.name))
    },
    async open(kernel, { path }) {
      const r = await run(kernel, READ, [path, String(MAX_EDIT), ''], { binary: true })
      if (r.code !== 0) throw new Error(r.err.trim() || `read failed (${r.code})`)
      if (r.out.includes(0)) throw new Error('not a text file')
      try { return new TextDecoder('utf-8', { fatal: true }).decode(r.out) } catch { throw new Error('not a UTF-8 text file') }
    },
  }
  return { ops, run, WORK, AS_USER, AS_ROOT }
}
