<script module>
  // The code workspace's files, next to the terminal: a folder tree and
  // CodeMirror 6 (loaded only when this opens, Terminal.svelte). It reads
  // and writes the machine's files through the frame, like the assistant's
  // vm_read / vm_write (frame.js, ops.js: ls, open, write, get). Text files
  // up to 2 MiB in the editor; images, sound, video and PDF shown as they
  // are (16 MiB at most, ops.js MAX_FILE); any file can be downloaded.
  // Saving checks first that the file did not change meanwhile (the
  // assistant may have written it). Several files open as tabs; in a git
  // repository the tree marks what changed and « Différences » shows the
  // open file against HEAD (committing stays with the terminal or the
  // assistant).
  import { EditorView, basicSetup } from 'codemirror'
  import { keymap } from '@codemirror/view'
  import { Compartment, EditorState } from '@codemirror/state'
  import { nord } from './nord-cm.js'

  const HOME = '/home/user/work'
  // Open tabs, the tree's top and its unfolded folders outlive the
  // component (the drawer's « Terminal » tab unmounts it).
  // A tab: { path, kind: 'text' | 'image' | 'audio' | 'video' | 'pdf' | 'binary',
  //   original, dirty (text), url, size (shown files; binary: no preview) }.
  const ws = $state({ root: HOME, tabs: [], active: null, unfolded: { [HOME]: true } })
  // The editor state of each text tab not on screen (path → EditorState):
  // its text, undo history and cursor come back when it is picked again.
  const states = new Map()
  const lang = new Compartment()
  // Set by the mounted component (the keymap outlives it, in the states).
  const hooks = { save: () => {} }

  const extensions = () => [
    basicSetup,
    nord,
    lang.of([]),
    keymap.of([{ key: 'Mod-s', preventDefault: true, run: () => { void hooks.save(); return true } }]),
    EditorView.updateListener.of((u) => {
      if (!u.docChanged) return
      const t = ws.tabs.find((x) => x.path === ws.active)
      if (t?.kind === 'text') t.dirty = u.state.doc.toString() !== t.original
    }),
    EditorView.theme({ '&': { height: '100%', fontSize: '13px' }, '.cm-scroller': { fontFamily: 'var(--mono, ui-monospace, monospace)' } }),
  ]
</script>

<script>
  import { onMount, untrack } from 'svelte'
  import { LanguageDescription } from '@codemirror/language'
  import { languages } from '@codemirror/language-data'
  import { cur, vmCall } from './vm.svelte.js'
  import Icon from './Icon.svelte'

  const MAX_MEDIA = 16 * 1024 * 1024
  // Shown as they are, by extension: [kind, type].
  const MEDIA = {
    png: ['image', 'image/png'], jpg: ['image', 'image/jpeg'], jpeg: ['image', 'image/jpeg'], gif: ['image', 'image/gif'],
    webp: ['image', 'image/webp'], avif: ['image', 'image/avif'], bmp: ['image', 'image/bmp'], ico: ['image', 'image/x-icon'],
    svg: ['image', 'image/svg+xml'],
    mp3: ['audio', 'audio/mpeg'], wav: ['audio', 'audio/wav'], ogg: ['audio', 'audio/ogg'], m4a: ['audio', 'audio/mp4'], flac: ['audio', 'audio/flac'],
    mp4: ['video', 'video/mp4'], webm: ['video', 'video/webm'], mov: ['video', 'video/quicktime'],
    pdf: ['pdf', 'application/pdf'],
  }
  // The folders read so far (path → entries).
  let tree = $state({})
  let error = $state('')
  let busy = $state(false)
  let host
  let view = null

  const join = (d, n) => (d === '/' ? '' : d) + '/' + n
  const parent = (d) => d.replace(/\/[^/]+$/, '') || '/'
  const base = (p) => p.split('/').pop()
  const ext = (p) => (/\.([^./]+)$/.exec(p)?.[1] ?? '').toLowerCase()
  const size = (n) => n < 1024 ? `${n} o` : n < 1048576 ? `${Math.round(n / 1024)} Ko` : `${(n / 1048576).toFixed(1)} Mo`
  const inRoot = (d) => d === ws.root || d.startsWith(ws.root === '/' ? '/' : ws.root + '/')
  const tab = $derived(ws.tabs.find((t) => t.path === ws.active) ?? null)
  const file = $derived(tab?.kind === 'text' ? tab : null)
  const media = $derived(tab && tab.kind !== 'text' ? tab : null)
  const dirty = $derived(!!file?.dirty)
  const current = $derived(tab?.path ?? null)

  async function read(d) {
    error = ''
    try { tree[d] = await vmCall('ls', { path: d }) }
    catch (e) { error = e.message }
  }

  async function toggle(d) {
    if (ws.unfolded[d]) { delete ws.unfolded[d]; return }
    ws.unfolded[d] = true
    if (!tree[d]) { await read(d); void readGit() }
  }

  /** The tree's top: another folder (« .. » goes up). */
  async function rootAt(d) {
    ws.root = d
    ws.unfolded[d] = true
    await read(d)
    void readGit()
  }

  /** Every folder unfolded, read again, and git's state (« ↻ Liste »). */
  async function refresh() {
    await Promise.all(Object.keys(ws.unfolded).filter(inRoot).map(read))
    await readGit()
  }

  async function bytes(path) {
    const r = await vmCall('get', { path })
    const bin = atob(r.data)
    const out = new Uint8Array(bin.length)
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i)
    return out
  }

  // ---- tabs ----
  /** The text on screen goes back to its tab's state before another shows. */
  function park() { if (file && view) states.set(file.path, view.state) }
  function showActive() {
    if (file && view && states.has(file.path)) view.setState(states.get(file.path))
  }
  function select(path) {
    if (path === ws.active) return
    park()
    ws.active = path
    diff = null; zoom = false
    showActive()
  }
  /** A tab opened (after the active one) or read again in place. */
  function put(t, state) {
    park()
    if (state) states.set(t.path, state)
    const i = ws.tabs.findIndex((x) => x.path === t.path)
    if (i >= 0) {
      if (ws.tabs[i].url && ws.tabs[i].url !== t.url) URL.revokeObjectURL(ws.tabs[i].url)
      ws.tabs[i] = t
    } else {
      const a = ws.tabs.findIndex((x) => x.path === ws.active)
      ws.tabs.splice(a < 0 ? ws.tabs.length : a + 1, 0, t)
    }
    ws.active = t.path
    diff = null; zoom = false
    showActive()
  }
  function forget(path) {
    const i = ws.tabs.findIndex((x) => x.path === path)
    if (i < 0) return
    if (ws.tabs[i].url) URL.revokeObjectURL(ws.tabs[i].url)
    states.delete(path)
    ws.tabs.splice(i, 1)
    if (ws.active === path) {
      ws.active = ws.tabs[Math.min(i, ws.tabs.length - 1)]?.path ?? null
      diff = null; zoom = false
      showActive()
    }
  }
  function closeTab(path) {
    const t = ws.tabs.find((x) => x.path === path)
    if (t?.dirty && !confirm(`${base(path)} : les changements ne sont pas enregistrés. Fermer quand même ?`)) return
    forget(path)
  }
  function renameTab(from, to) {
    const t = ws.tabs.find((x) => x.path === from)
    if (!t) return
    if (ws.active === from) park()
    if (states.has(from)) { states.set(to, states.get(from)); states.delete(from) }
    t.path = to
    if (ws.active === from) { ws.active = to; diff = null }
    if (t.kind === 'text') loadLang(to)
  }
  function loadLang(path) {
    const desc = LanguageDescription.matchFilename(languages, base(path))
    desc?.load().then((l) => {
      const effects = lang.reconfigure(l)
      if (file?.path === path && view) view.dispatch({ effects })
      else if (states.has(path)) states.set(path, states.get(path).update({ effects }).state)
    }).catch(() => {})
  }

  /** A file in a tab: picked if already open, else read (fresh: read again in place). */
  async function open(e, path, fresh = false) {
    if (!fresh && ws.tabs.some((t) => t.path === path)) { select(path); return }
    busy = true; error = ''
    try {
      const m = MEDIA[ext(path)]
      if (m) {
        if (e.size > MAX_MEDIA) throw new Error(`trop gros pour l'afficher ici (${size(e.size)}, 16 Mo au plus)`)
        const b = await bytes(path)
        put({ path, kind: m[0], url: URL.createObjectURL(new Blob([b], { type: m[1] })), size: b.length })
        return
      }
      let text
      try { text = await vmCall('open', { path }) }
      catch (err) {
        // Not text: shown as a file to download.
        if (/not a (UTF-8 )?text file|too big|bytes/.test(err.message)) {
          put({ path, kind: 'binary', url: null, size: e.size })
          return
        }
        throw err
      }
      put({ path, kind: 'text', original: text, dirty: false }, EditorState.create({ doc: text, extensions: extensions() }))
      loadLang(path)
    } catch (err) { error = `${base(path)} : ${err.message}` }
    finally { busy = false }
  }

  async function download() {
    if (!current || busy) return
    busy = true; error = ''
    try {
      const url = media?.url ?? URL.createObjectURL(new Blob([await bytes(current)]))
      const a = Object.assign(document.createElement('a'), { href: url, download: base(current) })
      document.body.append(a); a.click(); a.remove()
      if (url !== media?.url) setTimeout(() => URL.revokeObjectURL(url), 10_000)
    } catch (e) { error = `${base(current)} : ${e.message}` }
    finally { busy = false }
  }

  // ---- managing files: new, rename, delete, drop in, find by name ----
  // A path as one shell word (the member's own machine: quoting is for
  // names with spaces or quotes, not a barrier).
  const q = (s) => `'${String(s).replace(/'/g, `'\\''`)}'`
  /** Where a new or dropped file goes: the open file's folder, else the tree's top. */
  const here = () => (current ? parent(current) : ws.root)
  async function sh(command) {
    const out = await vmCall('exec', { command, cwd: ws.root, timeoutMs: 30_000 })
    if (!/^exit 0\b/.test(out)) throw new Error(out.replace(/^exit \d+\n?/, '').trim() || 'la commande a échoué')
    return out.replace(/^exit 0\n?/, '')
  }
  async function afterChange(dir) {
    await read(dir)
    ws.unfolded[dir] = true
    void readGit()
  }

  let naming = $state(null) // { what: 'new' | 'rename', value }
  function askName(what) {
    naming = { what, value: what === 'rename' && current ? base(current) : '' }
  }
  async function applyName() {
    const n = naming?.value.trim()
    const what = naming?.what
    if (!n) { naming = null; return }
    if (n.includes('/') && what === 'rename') { error = 'un nom, sans « / »'; return }
    busy = true; error = ''
    try {
      if (what === 'new') {
        const p = n.startsWith('/') ? n : join(here(), n)
        // An empty file by the shell (an empty write never sends the end of its input).
        await sh(`[ ! -e ${q(p)} ] || { echo 'ce fichier existe déjà' >&2; exit 1; }; mkdir -p -- ${q(parent(p))} && : > ${q(p)}`)
        naming = null
        await afterChange(parent(p))
        await open({ size: 0 }, p)
      } else if (current) {
        // The tab follows the file, unsaved changes included.
        const from = current, to = join(parent(from), n)
        await sh(`[ ! -e ${q(to)} ] || { echo 'ce nom existe déjà' >&2; exit 1; }; mv -n -- ${q(from)} ${q(to)} && test -e ${q(to)}`)
        naming = null
        renameTab(from, to)
        await afterChange(parent(to))
      }
    } catch (e) { error = e.message }
    finally { busy = false }
  }

  let deleting = $state(false)
  async function remove() {
    if (!current) return
    busy = true; error = ''
    try {
      const p = current, dir = parent(p)
      await sh(`rm -f -- ${q(p)}`)
      deleting = false
      forget(p)
      await afterChange(dir)
    } catch (e) { error = e.message }
    finally { busy = false }
  }

  // Dropped in (button or drag and drop): each file into here(), 16 MiB at most (vm_put's path).
  let dragging = $state(false)
  let picker = $state()
  async function drop(files) {
    dragging = false
    const list = [...(files ?? [])]
    if (!list.length) return
    busy = true; error = ''
    const dir = here()
    try {
      for (const f of list) {
        if (f.size > MAX_MEDIA) throw new Error(`${f.name} : trop gros (${size(f.size)}, 16 Mo au plus)`)
        const buf = new Uint8Array(await f.arrayBuffer())
        let bin = ''
        for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000))
        await vmCall('put', { path: join(dir, f.name), data: btoa(bin) })
      }
      await afterChange(dir)
    } catch (e) { error = e.message }
    finally { busy = false }
  }

  // Find by name under the tree's top (find, 60 at most).
  let query = $state('')
  let found = $state(null)
  let findTimer
  $effect(() => {
    const s = query.trim()
    clearTimeout(findTimer)
    if (!s) { found = null; return }
    findTimer = setTimeout(async () => {
      try {
        // BusyBox find (Alpine): no -printf; type and size by stat.
        const out = await sh(`find . -mindepth 1 -maxdepth 8 -not -path '*/.git/*' -not -path '*/node_modules/*' -iname ${q(`*${s}*`)} 2>/dev/null | head -n 60 | while IFS= read -r f; do if [ -d "$f" ]; then echo "d 0 \${f#./}"; else echo "f $(stat -c %s "$f" 2>/dev/null || echo 0) \${f#./}"; fi; done`)
        if (query.trim() === s) found = out.split('\n').filter(Boolean).map((l) => { const [type, sz, ...rest] = l.split(' '); return { dir: type === 'd', size: +sz, path: join(ws.root, rest.join(' ')) } })
      } catch (e) { if (query.trim() === s) { found = []; error = e.message } }
    }, 300)
  })

  // ---- git: what changed, in the tree ----
  // marks: path → M (modified), A (added to the index), D (deleted), ? (new,
  // not tracked), R (renamed), U (conflict); dirs: folders holding one;
  // untracked: whole new folders (git lists the folder, not its files).
  let git = $state({ marks: {}, dirs: {}, untracked: [] })
  const MARKS = { M: 'Modifié depuis le dernier commit', A: 'Ajouté (dans l\'index)', D: 'Supprimé (encore dans le dernier commit)', '?': 'Nouveau (pas encore suivi par git)', R: 'Renommé', U: 'En conflit' }
  // git's C-style quoting (core.quotePath off: only quotes, backslashes, control characters).
  const unq = (s) => { if (!s.startsWith('"')) return s; try { return JSON.parse(s) } catch { return s.slice(1, -1) } }
  const mark = (p) => git.marks[p] ?? (git.untracked.some((u) => p.startsWith(u + '/')) ? '?' : null)
  let gitRun = 0
  async function readGit() {
    // The repositories holding the tree's top, its unfolded folders and the top's own folders.
    const dirs = [...new Set([ws.root, ...Object.keys(ws.unfolded).filter(inRoot), ...(tree[ws.root] ?? []).filter((e) => e.dir).map((e) => join(ws.root, e.name))])]
    const run = ++gitRun
    let out
    try {
      out = await sh(`for d in ${dirs.map(q).join(' ')}; do git -C "$d" rev-parse --show-toplevel 2>/dev/null; done | sort -u | while IFS= read -r top; do echo "@@$top"; git -C "$top" -c core.quotePath=false status --porcelain -unormal 2>/dev/null; done; true`)
    } catch { return } // no git state: the tree stays as it is
    if (run !== gitRun) return
    const marks = {}, gdirs = {}, untracked = []
    let top = null
    const add = (p, m) => {
      marks[p] = m
      for (let d = parent(p); ; d = parent(d)) { gdirs[d] = true; if (d.length <= top.length || d === '/') break }
    }
    for (const l of out.split('\n')) {
      if (l.startsWith('@@')) { top = l.slice(2); continue }
      if (!top || l.length < 4) continue
      const x = l[0], y = l[1]
      let rest = l.slice(3)
      if (x === 'R' || x === 'C') {
        const [from, to] = rest.split(' -> ')
        if (x === 'R') add(join(top, unq(from)), 'D')
        rest = to ?? from
      }
      let p = join(top, unq(rest))
      const m = x === '?' ? '?' : x === 'U' || y === 'U' || (x === 'A' && y === 'A') || (x === 'D' && y === 'D') ? 'U'
        : x === 'D' || y === 'D' ? 'D' : x === 'A' ? 'A' : x === 'R' ? 'R' : 'M'
      if (m === '?' && p.endsWith('/')) { p = p.slice(0, -1); untracked.push(p) }
      add(p, m)
    }
    git = { marks, dirs: gdirs, untracked }
  }
  /** Deleted files still in the last commit: shown, struck out, under their folder. */
  const ghosts = (d) => Object.keys(git.marks).filter((p) => git.marks[p] === 'D' && parent(p) === d && !(tree[d] ?? []).some((e) => join(d, e.name) === p)).sort()

  // ---- the open file against HEAD (git diff, before committing) ----
  // { path, state: 'head' | 'new' | 'norepo', unsaved, rows, added, removed, binary, cut }
  let diff = $state(null)
  const DIFF_TMP = '/tmp/wgd-editor-diff'
  async function showDiff() {
    if (diff) { diff = null; return }
    if (!file || busy) return
    const t = file
    busy = true; error = ''
    try {
      // Unsaved changes count: the text on screen is compared, not the disk.
      const text = view.state.doc.toString()
      const unsaved = text !== t.original
      if (unsaved) await vmCall('write', { path: DIFF_TMP, content: text })
      const out = await sh(`cd -- ${q(parent(t.path))} || exit 1
git rev-parse --is-inside-work-tree >/dev/null 2>&1 || { echo norepo; exit 0; }
a=$(mktemp)
if git cat-file -e ${q('HEAD:./' + base(t.path))} 2>/dev/null; then echo head; git show ${q('HEAD:./' + base(t.path))} > "$a"; else echo new; fi
git diff --no-index --no-color -U3 -- "$a" ${q(unsaved ? DIFF_TMP : t.path)}; s=$?
rm -f "$a"; [ $s -le 1 ]`)
      const [state, ...lines] = out.split('\n')
      const rows = []
      let a = 0, b = 0, added = 0, removed = 0, on = false
      for (const l of lines) {
        const h = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@ ?(.*)$/.exec(l)
        if (h) { on = true; a = +h[1]; b = +h[2]; rows.push({ kind: 'hunk', b: Math.max(b, 1), text: h[3] }); continue }
        if (!on) continue
        if (l[0] === '+') { rows.push({ kind: 'add', b: b++, text: l.slice(1) }); added++ }
        else if (l[0] === '-') { rows.push({ kind: 'del', a: a++, text: l.slice(1) }); removed++ }
        else if (l[0] === ' ') rows.push({ kind: 'same', a: a++, b: b++, text: l.slice(1) })
        else if (l[0] === '\\') rows.push({ kind: 'note', text: 'pas de fin de ligne à la fin du fichier' })
      }
      diff = { path: t.path, state: state.trim(), unsaved, rows, added, removed, binary: /^Binary files/m.test(out), cut: /characters cut \.\.\.\]/.test(out) }
    } catch (e) { error = `Différences : ${e.message}` }
    finally { busy = false }
  }
  /** From a line of the diff to that line in the editor. */
  function goTo(line) {
    diff = null
    if (!view || !line) return
    const l = view.state.doc.line(Math.min(Math.max(line, 1), view.state.doc.lines))
    view.dispatch({ selection: { anchor: l.from }, scrollIntoView: true })
    view.focus()
  }

  let zoom = $state(false)

  async function save() {
    if (!file || busy) return
    const t = file
    busy = true; error = ''
    try {
      const now = await vmCall('open', { path: t.path }).catch(() => null)
      if (now !== null && now !== t.original && !confirm('Ce fichier a changé dans la machine depuis son ouverture (l\'assistant ?). L\'écraser avec votre version ?')) return
      const text = (ws.active === t.path ? view.state : states.get(t.path)).doc.toString()
      await vmCall('write', { path: t.path, content: text })
      t.original = text
      t.dirty = (ws.active === t.path ? view.state : states.get(t.path))?.doc.toString() !== text
      if (diff?.path === t.path) diff = null
      void readGit()
    } catch (e) { error = e.message }
    finally { busy = false }
  }
  hooks.save = save

  async function reload() {
    if (!tab) return
    if (tab.dirty && !confirm('Les changements de ce fichier ne sont pas enregistrés. Les abandonner ?')) return
    await open({ size: tab.size ?? 0 }, tab.path, true)
  }

  onMount(() => {
    view = new EditorView({ parent: host, extensions: extensions() })
    showActive()
    return () => { park(); view.destroy(); view = null }
  })

  // The tree once the machine is ready (and again after a restart).
  $effect(() => { if (cur().state === 'ready') untrack(() => { tree = {}; void refresh() }) })
</script>

{#snippet gmark(p)}
  {@const m = mark(p)}
  {#if m}<span class="g g{m === '?' ? 'N' : m}" title={MARKS[m]}>{m}</span>{/if}
{/snippet}

{#snippet folder(d, depth)}
  {#each tree[d] ?? [] as e (e.name)}
    {@const p = join(d, e.name)}
    {@const m = mark(p)}
    <li>
      <button class:on={current === p} class="m{m === '?' ? 'N' : m ?? ''}" style="padding-left: {6 + depth * 14}px" onclick={() => (e.dir ? toggle(p) : open(e, p))} title={e.name} aria-expanded={e.dir ? !!ws.unfolded[p] : undefined}>
        {#if e.dir}<span class="tw" class:down={ws.unfolded[p]}><Icon name="chevron" size={12} /></span><Icon name="folder" size={14} />
        {:else}<span class="tw"></span><Icon name={MEDIA[ext(e.name)] ? (MEDIA[ext(e.name)][0] === 'image' ? 'image' : 'file') : 'file'} size={14} />{/if}
        <span class="n">{e.name}</span>
        {#if e.dir}{#if m}{@render gmark(p)}{:else if git.dirs[p]}<span class="gdot" title="Contient des changements (git)"></span>{/if}
        {:else}<span class="s">{size(e.size)}</span>{@render gmark(p)}{/if}
      </button>
    </li>
    {#if e.dir && ws.unfolded[p]}
      {#if !tree[p]}<li class="wait" style="padding-left: {34 + depth * 14}px">…</li>{/if}
      {@render folder(p, depth + 1)}
    {/if}
  {/each}
  {#each ghosts(d) as p (p)}
    <li class="ghost" style="padding-left: {6 + depth * 14}px" title={MARKS.D}><span class="tw"></span><Icon name="file" size={14} /> <span class="n">{base(p)}</span><span class="g gD">D</span></li>
  {/each}
{/snippet}

<div class="ed">
  <nav class="files" class:dragging aria-label="Fichiers de la machine"
    ondragover={(e) => { if (cur().state === 'ready' && e.dataTransfer?.types?.includes('Files')) { e.preventDefault(); dragging = true } }}
    ondragleave={(e) => { if (!e.currentTarget.contains(e.relatedTarget)) dragging = false }}
    ondrop={(e) => { e.preventDefault(); void drop(e.dataTransfer?.files) }}>
    <!-- Cut on the left (rtl) to keep the end in view; the marks keep the slashes where they are. -->
    <div class="path" title={ws.root}>{`‎${ws.root}‎`}</div>
    {#if cur().state !== 'ready'}
      <p class="hint">{cur().src ? 'La machine démarre…' : 'La machine est éteinte.'}</p>
    {:else}
      <div class="tools">
        <input class="find" type="search" placeholder="Chercher un fichier…" bind:value={query} id="files-find" aria-label="Chercher un fichier par son nom" />
        <button onclick={() => askName('new')} title="Nouveau fichier ici" aria-label="Nouveau fichier"><Icon name="plus" size={14} /></button>
        <button onclick={() => picker.click()} title="Déposer des fichiers ici (16 Mo au plus chacun)" aria-label="Déposer des fichiers"><Icon name="clip" size={14} /></button>
        <input type="file" multiple hidden bind:this={picker} onchange={(e) => { void drop(e.currentTarget.files); e.currentTarget.value = '' }} />
      </div>
      {#if found}
        <ul>
          {#each found as f (f.path)}
            <li><button class:on={current === f.path} onclick={() => { if (f.dir) { query = ''; void rootAt(f.path) } else void open({ size: f.size }, f.path) }} title={f.path}>
              <Icon name={f.dir ? 'folder' : 'file'} size={14} /> <span class="n">{f.path.replace(ws.root === '/' ? '/' : ws.root + '/', '')}</span>{#if !f.dir}<span class="s">{size(f.size)}</span>{/if}{@render gmark(f.path)}
            </button></li>
          {:else}
            <li class="wait">Rien de ce nom ici.</li>
          {/each}
        </ul>
      {:else}
        <ul>
          {#if ws.root !== '/'}<li><button onclick={() => rootAt(parent(ws.root))} title="Dossier parent"><span class="tw"></span><Icon name="folder" size={14} /> ..</button></li>{/if}
          {@render folder(ws.root, 0)}
        </ul>
      {/if}
      {#if dragging}<div class="dropnote">Déposer dans {here().replace(HOME, '~')}</div>{/if}
    {/if}
  </nav>
  <section class="main">
    {#if ws.tabs.length}
      <div class="ftabs" role="tablist" aria-label="Fichiers ouverts">
        {#each ws.tabs as t (t.path)}
          {@const m = mark(t.path)}
          <div class="ftab" class:on={t.path === ws.active} class:dirty={t.dirty} title={t.path}>
            <button role="tab" aria-selected={t.path === ws.active} class="m{m === '?' ? 'N' : m ?? ''}" onclick={() => select(t.path)} onauxclick={(e) => { if (e.button === 1) closeTab(t.path) }}>{base(t.path)}{#if t.dirty}<span class="dot" title="Pas enregistré"> •</span>{/if}</button>
            <button class="x" aria-label="Fermer {base(t.path)}" title="Fermer" onclick={() => closeTab(t.path)}>×</button>
          </div>
        {/each}
      </div>
    {/if}
    <div class="bar">
      {#if naming}
        <div class="naming" role="group" aria-label={naming.what === 'new' ? 'Nouveau fichier' : 'Renommer'}>
          <label for="files-name">{naming.what === 'new' ? `Nouveau fichier dans ${here().replace(HOME, '~')}` : 'Nouveau nom'}</label>
          <!-- svelte-ignore a11y_autofocus -->
          <input id="files-name" bind:value={naming.value} autofocus spellcheck="false" autocomplete="off" onkeydown={(e) => { if (e.key === 'Escape') naming = null; else if (e.key === 'Enter') { e.preventDefault(); void applyName() } }} />
          <button type="button" disabled={busy || !naming.value.trim()} onclick={() => void applyName()}>{naming.what === 'new' ? 'Créer' : 'Renommer'}</button>
          <button type="button" onclick={() => (naming = null)}>Annuler</button>
          {#if error}<span class="err" role="alert">{error}</span>{/if}
        </div>
      {:else if deleting}
        <span class="name ask">Supprimer {current ? base(current) : ''} de la machine ?</span>
        <button class="danger" disabled={busy} onclick={remove}>Supprimer</button>
        <button onclick={() => (deleting = false)}>Annuler</button>
      {:else}
      <span class="name" title={current ?? ''}>{current ? current.replace(HOME + '/', '') : 'Aucun fichier ouvert'}{dirty ? ' •' : ''}</span>
      {#if error}<span class="err" role="alert">{error}</span>{/if}
      <button onclick={showDiff} disabled={!file || (busy && !diff)} class:active={!!diff} title="Comparer avec le dernier commit (HEAD), changements non enregistrés compris">{diff ? 'Éditeur' : 'Différences'}</button>
      <button onclick={() => askName('rename')} disabled={!current || busy} title="Renommer ce fichier">Renommer</button>
      <button onclick={() => (deleting = true)} disabled={!current || busy} title="Supprimer ce fichier"><Icon name="trash" size={14} /></button>
      <button onclick={refresh} disabled={cur().state !== 'ready'} title="Rafraîchir les dossiers et l'état git">↻ Liste</button>
      <button onclick={reload} disabled={!current || busy} title="Relire le fichier depuis la machine">Relire</button>
      <button onclick={download} disabled={!current || busy} title="Télécharger ce fichier"><Icon name="down" size={14} /> Télécharger</button>
      <button class="save" onclick={save} disabled={!file || !dirty || busy} title="Enregistrer (Ctrl+S)"><Icon name="save" size={14} /> Enregistrer</button>
      {/if}
    </div>
    <div class="cm" bind:this={host} class:hidden={!file || (diff && diff.path === current)}></div>
    {#if diff && diff.path === current}
      <div class="diff" aria-label="Différences avec le dernier commit">
        <p class="dhead">
          {#if diff.state === 'norepo'}Ce fichier n'est pas dans un dépôt git : rien à comparer.
          {:else}
            {diff.state === 'new' ? 'Nouveau fichier, pas encore dans un commit' : 'Comparé au dernier commit (HEAD)'}{diff.unsaved ? ', changements non enregistrés compris' : ''} :
            <span class="plus">+{diff.added} ligne{diff.added > 1 ? 's' : ''} ajoutée{diff.added > 1 ? 's' : ''}</span>,
            <span class="minus">−{diff.removed} retirée{diff.removed > 1 ? 's' : ''}</span>.
            {#if diff.cut}<em>Trop long : le milieu est coupé.</em>{/if}
          {/if}
        </p>
        {#if diff.state !== 'norepo'}
          {#if diff.binary}<p class="hint">Fichier binaire : pas de comparaison ligne à ligne.</p>
          {:else if !diff.rows.length}<p class="hint">Aucune différence avec le dernier commit.</p>
          {:else}
            <div class="drows">
              {#each diff.rows as r, i (i)}
                {#if r.kind === 'hunk'}<button class="dr hunk" onclick={() => goTo(r.b)} title="Aller à cette ligne dans l'éditeur">Vers la ligne {r.b}{r.text ? ` · ${r.text}` : ''}</button>
                {:else if r.kind === 'note'}<div class="dr note">{r.text}</div>
                {:else}
                  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
                  <div class="dr {r.kind}" ondblclick={() => r.b && goTo(r.b)}><span class="ln">{r.a ?? ''}</span><span class="ln">{r.b ?? ''}</span><span class="sg">{r.kind === 'add' ? '+' : r.kind === 'del' ? '−' : ''}</span><span class="tx">{r.text}</span></div>
                {/if}
              {/each}
            </div>
          {/if}
        {/if}
      </div>
    {:else if media}
      <div class="media" class:zoomed={zoom}>
        {#if media.kind === 'image'}<button class="imgbtn" class:zoom onclick={() => (zoom = !zoom)} title={zoom ? 'Ajuster à la fenêtre' : 'Taille réelle'}><img src={media.url} alt={base(media.path)} /></button>
        {:else if media.kind === 'audio'}<audio src={media.url} controls></audio>
        {:else if media.kind === 'video'}<!-- svelte-ignore a11y_media_has_caption --><video src={media.url} controls></video>
        {:else if media.kind === 'pdf'}<iframe src={media.url} title={base(media.path)}></iframe>
        {:else}<p class="hint center">Fichier binaire ({size(media.size)}) : pas d'aperçu ici. « Télécharger » pour l'ouvrir sur votre appareil.</p>{/if}
      </div>
    {:else if !file}<p class="hint center">Choisissez un fichier à gauche : texte (2 Mo au plus) dans l'éditeur, images, sons, vidéos et PDF affichés (16 Mo au plus).</p>{/if}
  </section>
</div>

<style>
  .ed { position: absolute; inset: 0; display: grid; grid-template-columns: minmax(180px, 26%) minmax(0, 1fr); grid-template-rows: minmax(0, 1fr); background: var(--wg-code-bg); color: var(--wg-code-text); font-size: 13px; }
  .files { border-right: 1px solid var(--wg-code-line); overflow: auto; min-width: 0; min-height: 0; }
  .path { padding: 6px 10px; color: var(--wg-code-note); font: 12px var(--mono, monospace); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; direction: rtl; text-align: left; }
  ul { list-style: none; margin: 0; padding: 0 4px 8px; }
  li button { display: flex; align-items: center; gap: 5px; width: 100%; padding: 3px 6px; border: 0; border-radius: 6px; background: none; color: inherit; font: inherit; text-align: left; cursor: pointer; }
  li button:hover { background: var(--wg-surface); }
  li button.on { background: var(--wg-code-line); }
  .wait { color: var(--wg-faint); padding: 2px 0; }
  .tw { width: 12px; flex: none; display: inline-flex; transition: transform .12s; color: var(--wg-code-note); }
  .tw.down { transform: rotate(90deg); }
  .n { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .s { color: var(--wg-faint); font-size: 11px; flex: none; }
  /* git: the name colored, a letter at the end of the row */
  .mM .n, button.mM { color: var(--wg-warn); }
  .mA .n, .mN .n, button.mA, button.mN { color: var(--wg-ok); }
  .mR .n, button.mR { color: var(--wg-accent-2); }
  .mU .n, button.mU, .mD .n { color: var(--wg-error); }
  .g { flex: none; width: 12px; text-align: center; font: 600 11px var(--mono, monospace); }
  .gM { color: var(--wg-warn); } .gA, .gN { color: var(--wg-ok); } .gR { color: var(--wg-accent-2); } .gD, .gU { color: var(--wg-error); }
  .gdot { flex: none; width: 6px; height: 6px; margin: 0 3px; border-radius: 50%; background: var(--wg-warn); opacity: .8; }
  .ghost { display: flex; align-items: center; gap: 5px; padding: 3px 6px; color: var(--wg-faint); }
  .ghost .n { text-decoration: line-through; }
  .main { display: flex; flex-direction: column; min-width: 0; min-height: 0; position: relative; }
  .ftabs { display: flex; flex: none; overflow-x: auto; border-bottom: 1px solid var(--wg-code-line); scrollbar-width: thin; }
  .ftab { display: flex; align-items: center; flex: none; max-width: 220px; border-right: 1px solid var(--wg-code-line); color: var(--wg-code-note); }
  .ftab.on { background: var(--wg-surface); color: var(--wg-text); box-shadow: inset 0 -2px 0 var(--wg-accent-3, var(--wg-accent)); }
  .ftab button { border: 0; background: none; color: inherit; font: 12px var(--mono, monospace); cursor: pointer; }
  .ftab button[role=tab] { padding: 6px 4px 6px 10px; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ftab .dot { color: var(--wg-accent-3, var(--wg-accent)); }
  .ftab .x { width: 22px; height: 22px; margin-right: 4px; border-radius: 5px; font-size: 14px; line-height: 1; color: var(--wg-code-note); }
  .ftab .x:hover { background: var(--wg-code-line); color: var(--wg-text); }
  /* Too narrow for all its buttons: on two lines, never past the drawer (QA #42). */
  .bar { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 6px; min-height: 34px; padding: 4px 8px; border-bottom: 1px solid var(--wg-code-line); flex: none; }
  .name { flex: 1 1 140px; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font: 12px var(--mono, monospace); color: var(--wg-text); }
  .err { color: var(--wg-error); font-size: 12px; max-width: 40%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bar button { display: inline-flex; flex: none; white-space: nowrap; align-items: center; gap: 5px; height: 26px; padding: 0 8px; border: 0; border-radius: 7px; background: transparent; color: var(--wg-code-note); font: inherit; font-size: 12px; cursor: pointer; }
  .bar button:hover:not(:disabled) { background: var(--wg-surface); color: var(--wg-text); }
  .bar button:disabled { opacity: .45; cursor: default; }
  .bar button.active { background: var(--wg-surface); color: var(--wg-text); }
  .save:not(:disabled) { color: var(--wg-accent-3); }
  .cm { flex: 1; min-height: 0; }
  .cm.hidden { display: none; }
  .diff { flex: 1; min-height: 0; overflow: auto; font: 12px/1.5 var(--mono, monospace); }
  .dhead { margin: 0; padding: 8px 12px; color: var(--wg-code-note); font-family: var(--wg-font, inherit); border-bottom: 1px solid var(--wg-code-line); position: sticky; top: 0; background: var(--wg-code-bg); z-index: 1; }
  .dhead .plus { color: var(--wg-ok); } .dhead .minus { color: var(--wg-error); }
  .drows { min-width: max-content; padding-bottom: 12px; }
  .dr { display: flex; white-space: pre; }
  .dr .ln { flex: none; width: 4.5em; padding-right: 8px; text-align: right; color: var(--wg-faint); user-select: none; }
  .dr .sg { flex: none; width: 1.5em; text-align: center; user-select: none; }
  .dr .tx { padding-right: 16px; }
  .dr.add { background: color-mix(in srgb, var(--wg-ok) 16%, transparent); }
  .dr.add .sg { color: var(--wg-ok); }
  .dr.del { background: color-mix(in srgb, var(--wg-error) 16%, transparent); }
  .dr.del .sg { color: var(--wg-error); }
  .dr.hunk { width: 100%; margin-top: 8px; padding: 2px 12px; border: 0; background: var(--wg-surface); color: var(--wg-accent-2); font: inherit; text-align: left; cursor: pointer; }
  .dr.hunk:first-child { margin-top: 0; }
  .dr.note { padding-left: 10.5em; color: var(--wg-faint); font-style: italic; }
  .media { flex: 1; min-height: 0; display: flex; align-items: center; justify-content: center; padding: 12px; overflow: auto;
    background: repeating-conic-gradient(color-mix(in srgb, var(--wg-code-line) 60%, transparent) 0 25%, transparent 0 50%) 0 0 / 16px 16px; }
  .imgbtn { border: 0; padding: 0; background: none; cursor: zoom-in; max-width: 100%; max-height: 100%; display: flex; }
  .imgbtn.zoom { cursor: zoom-out; max-width: none; max-height: none; }
  .media img { max-width: 100%; max-height: 100%; object-fit: contain; }
  .media.zoomed { align-items: flex-start; justify-content: flex-start; }
  .imgbtn.zoom img { max-width: none; max-height: none; image-rendering: pixelated; }
  .files { position: relative; }
  .files.dragging { outline: 2px dashed var(--wg-accent-3, var(--accent)); outline-offset: -4px; }
  .dropnote { position: sticky; bottom: 0; margin: 6px; padding: 6px 8px; border-radius: 8px; background: var(--wg-surface); color: var(--wg-text); font-size: 12px; text-align: center; }
  .tools { display: flex; gap: 4px; padding: 0 6px 6px; }
  .find { flex: 1; min-width: 0; height: 26px; padding: 0 8px; border: 1px solid var(--wg-code-line); border-radius: 7px; background: transparent; color: var(--wg-text); font: inherit; font-size: 12px; }
  .tools button { flex: none; width: 26px; height: 26px; display: inline-flex; align-items: center; justify-content: center; border: 0; border-radius: 7px; background: transparent; color: var(--wg-code-note); cursor: pointer; }
  .tools button:hover { background: var(--wg-surface); color: var(--wg-text); }
  .naming { display: flex; align-items: center; gap: 6px; flex: 1; min-width: 0; flex-wrap: wrap; }
  .naming label { font-size: 12px; color: var(--wg-code-note); }
  .naming input { flex: 1; min-width: 120px; height: 24px; padding: 0 8px; border: 1px solid var(--wg-code-line); border-radius: 6px; background: transparent; color: var(--wg-text); font: 12px var(--mono, monospace); }
  .ask { color: var(--wg-text); }
  .bar button.danger { color: var(--wg-error); }
  .media video { max-width: 100%; max-height: 100%; }
  .media audio { width: min(480px, 100%); }
  .media iframe { width: 100%; height: 100%; border: 0; background: #fff; }
  .hint { margin: 10px; color: var(--wg-faint); }
  .center { margin: auto; text-align: center; padding: 16px; }
  @media (max-width: 640px) { .ed { grid-template-columns: 1fr; grid-template-rows: minmax(0, 35%) minmax(0, 1fr); } .files { border-right: 0; border-bottom: 1px solid var(--wg-code-line); } .bar button { padding: 0 6px; } }
</style>
