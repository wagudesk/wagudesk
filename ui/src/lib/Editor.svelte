<script>
  // The code workspace's files, next to the terminal: a folder tree and
  // CodeMirror 6 (loaded only when this opens, Terminal.svelte). It reads
  // and writes the machine's files through the frame, like the assistant's
  // vm_read / vm_write (frame.js, ops.js: ls, open, write, get). Text files
  // up to 2 MiB in the editor; images, sound, video and PDF shown as they
  // are (16 MiB at most, ops.js MAX_FILE); any file can be downloaded.
  // Saving checks first that the file did not change meanwhile (the
  // assistant may have written it).
  import { onMount, untrack } from 'svelte'
  import { EditorView, basicSetup } from 'codemirror'
  import { keymap } from '@codemirror/view'
  import { Compartment, EditorState } from '@codemirror/state'
  import { LanguageDescription } from '@codemirror/language'
  import { languages } from '@codemirror/language-data'
  import { nord } from './nord-cm.js'
  import { vm, vmCall } from './vm.svelte.js'
  import Icon from './Icon.svelte'

  const HOME = '/home/user/work'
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
  let root = $state(HOME)
  // The folders read so far (path → entries) and those unfolded.
  let tree = $state({})
  let unfolded = $state({ [HOME]: true })
  let file = $state(null) // { path, original }
  // A file shown, not edited: { path, kind, url, size } (kind binary: no preview).
  let media = $state(null)
  let dirty = $state(false)
  let error = $state('')
  let busy = $state(false)
  let host
  let view = null
  const lang = new Compartment()

  const join = (d, n) => (d === '/' ? '' : d) + '/' + n
  const parent = (d) => d.replace(/\/[^/]+$/, '') || '/'
  const base = (p) => p.split('/').pop()
  const ext = (p) => (/\.([^./]+)$/.exec(p)?.[1] ?? '').toLowerCase()
  const size = (n) => n < 1024 ? `${n} o` : n < 1048576 ? `${Math.round(n / 1024)} Ko` : `${(n / 1048576).toFixed(1)} Mo`
  const current = $derived(file?.path ?? media?.path ?? null)

  async function read(d) {
    error = ''
    try { tree[d] = await vmCall('ls', { path: d }) }
    catch (e) { error = e.message }
  }

  async function toggle(d) {
    if (unfolded[d]) { delete unfolded[d]; return }
    unfolded[d] = true
    if (!tree[d]) await read(d)
  }

  /** The tree's top: another folder (« .. » goes up). */
  async function rootAt(d) {
    root = d
    unfolded[d] = true
    await read(d)
  }

  /** Every folder unfolded, read again (« ↻ Liste »). */
  async function refresh() {
    await Promise.all(Object.keys(unfolded).filter((d) => d === root || d.startsWith(root === '/' ? '/' : root + '/')).map(read))
  }

  function leave() {
    if (media?.url) URL.revokeObjectURL(media.url)
    media = null
  }

  async function bytes(path) {
    const r = await vmCall('get', { path })
    const bin = atob(r.data)
    const out = new Uint8Array(bin.length)
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i)
    return out
  }

  async function open(e, path) {
    if (dirty && !confirm('Les changements de ce fichier ne sont pas enregistrés. Les abandonner ?')) return
    busy = true; error = ''
    try {
      const m = MEDIA[ext(path)]
      if (m) {
        if (e.size > MAX_MEDIA) throw new Error(`trop gros pour l'afficher ici (${size(e.size)}, 16 Mo au plus)`)
        const b = await bytes(path)
        leave()
        file = null; dirty = false
        media = { path, kind: m[0], url: URL.createObjectURL(new Blob([b], { type: m[1] })), size: b.length }
        return
      }
      let text
      try { text = await vmCall('open', { path }) }
      catch (err) {
        // Not text: shown as a file to download.
        if (/not a (UTF-8 )?text file|too big|bytes/.test(err.message)) {
          leave()
          file = null; dirty = false
          media = { path, kind: 'binary', url: null, size: e.size }
          return
        }
        throw err
      }
      leave()
      file = { path, original: text }
      view.setState(EditorState.create({ doc: text, extensions: extensions() }))
      dirty = false
      const desc = LanguageDescription.matchFilename(languages, base(path))
      if (desc) desc.load().then((l) => { if (file?.path === path) view.dispatch({ effects: lang.reconfigure(l) }) }).catch(() => {})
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

  async function save() {
    if (!file || busy) return
    busy = true; error = ''
    try {
      const now = await vmCall('open', { path: file.path }).catch(() => null)
      if (now !== null && now !== file.original && !confirm('Ce fichier a changé dans la machine depuis son ouverture (l\'assistant ?). L\'écraser avec votre version ?')) return
      const text = view.state.doc.toString()
      await vmCall('write', { path: file.path, content: text })
      file = { ...file, original: text }
      dirty = false
    } catch (e) { error = e.message }
    finally { busy = false }
  }

  async function reload() {
    if (file) {
      const p = file.path
      dirty = false
      await open({ size: 0 }, p)
    } else if (media) {
      await open({ size: media.size }, media.path)
    }
  }

  const extensions = () => [
    basicSetup,
    nord,
    lang.of([]),
    keymap.of([{ key: 'Mod-s', preventDefault: true, run: () => { void save(); return true } }]),
    EditorView.updateListener.of((u) => { if (u.docChanged) dirty = u.state.doc.toString() !== file?.original }),
    EditorView.theme({ '&': { height: '100%', fontSize: '13px' }, '.cm-scroller': { fontFamily: 'var(--mono, ui-monospace, monospace)' } }),
  ]

  onMount(() => {
    view = new EditorView({ parent: host, extensions: extensions() })
    return () => { view.destroy(); leave() }
  })

  // The tree once the machine is ready (and again after a restart).
  $effect(() => { if (vm.state === 'ready') untrack(() => { tree = {}; void refresh() }) })
</script>

{#snippet folder(d, depth)}
  {#each tree[d] ?? [] as e (e.name)}
    {@const p = join(d, e.name)}
    <li>
      <button class:on={current === p} style="padding-left: {6 + depth * 14}px" onclick={() => (e.dir ? toggle(p) : open(e, p))} title={e.name} aria-expanded={e.dir ? !!unfolded[p] : undefined}>
        {#if e.dir}<span class="tw" class:down={unfolded[p]}><Icon name="chevron" size={12} /></span><Icon name="folder" size={14} />
        {:else}<span class="tw"></span><Icon name={MEDIA[ext(e.name)] ? (MEDIA[ext(e.name)][0] === 'image' ? 'image' : 'file') : 'file'} size={14} />{/if}
        <span class="n">{e.name}</span>
        {#if !e.dir}<span class="s">{size(e.size)}</span>{/if}
      </button>
    </li>
    {#if e.dir && unfolded[p]}
      {#if !tree[p]}<li class="wait" style="padding-left: {34 + depth * 14}px">…</li>{/if}
      {@render folder(p, depth + 1)}
    {/if}
  {/each}
{/snippet}

<div class="ed">
  <nav class="files" aria-label="Fichiers de la machine">
    <!-- Cut on the left (rtl) to keep the end in view; the marks keep the slashes where they are. -->
    <div class="path" title={root}>{`\u200e${root}\u200e`}</div>
    {#if vm.state !== 'ready'}
      <p class="hint">{vm.src ? 'La machine démarre…' : 'La machine est éteinte.'}</p>
    {:else}
      <ul>
        {#if root !== '/'}<li><button onclick={() => rootAt(parent(root))} title="Dossier parent"><span class="tw"></span><Icon name="folder" size={14} /> ..</button></li>{/if}
        {@render folder(root, 0)}
      </ul>
    {/if}
  </nav>
  <section class="main">
    <div class="bar">
      <span class="name" title={current ?? ''}>{current ? current.replace(HOME + '/', '') : 'Aucun fichier ouvert'}{dirty ? ' •' : ''}</span>
      {#if error}<span class="err" role="alert">{error}</span>{/if}
      <button onclick={refresh} disabled={vm.state !== 'ready'} title="Rafraîchir les dossiers">↻ Liste</button>
      <button onclick={reload} disabled={!current || busy} title="Relire le fichier depuis la machine">Relire</button>
      <button onclick={download} disabled={!current || busy} title="Télécharger ce fichier"><Icon name="down" size={14} /> Télécharger</button>
      <button class="save" onclick={save} disabled={!file || !dirty || busy} title="Enregistrer (Ctrl+S)"><Icon name="save" size={14} /> Enregistrer</button>
    </div>
    <div class="cm" bind:this={host} class:hidden={!file}></div>
    {#if media}
      <div class="media">
        {#if media.kind === 'image'}<img src={media.url} alt={base(media.path)} />
        {:else if media.kind === 'audio'}<audio src={media.url} controls></audio>
        {:else if media.kind === 'video'}<!-- svelte-ignore a11y_media_has_caption --><video src={media.url} controls></video>
        {:else if media.kind === 'pdf'}<iframe src={media.url} title={base(media.path)}></iframe>
        {:else}<p class="hint center">Fichier binaire ({size(media.size)}) : pas d'aperçu ici. « Télécharger » pour l'ouvrir sur votre appareil.</p>{/if}
      </div>
    {:else if !file}<p class="hint center">Choisissez un fichier à gauche : texte (2 Mo au plus) dans l'éditeur, images, sons, vidéos et PDF affichés (16 Mo au plus).</p>{/if}
  </section>
</div>

<style>
  .ed { position: absolute; inset: 0; display: grid; grid-template-columns: minmax(180px, 26%) 1fr; background: var(--wg-code-bg); color: var(--wg-code-text); font-size: 13px; }
  .files { border-right: 1px solid var(--wg-code-line); overflow: auto; min-width: 0; }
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
  .main { display: flex; flex-direction: column; min-width: 0; min-height: 0; position: relative; }
  .bar { display: flex; align-items: center; gap: 6px; height: 34px; padding: 0 8px; border-bottom: 1px solid var(--wg-code-line); flex: none; }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font: 12px var(--mono, monospace); color: var(--wg-text); }
  .err { color: var(--wg-error); font-size: 12px; max-width: 40%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bar button { display: inline-flex; align-items: center; gap: 5px; height: 26px; padding: 0 8px; border: 0; border-radius: 7px; background: transparent; color: var(--wg-code-note); font: inherit; font-size: 12px; cursor: pointer; }
  .bar button:hover:not(:disabled) { background: var(--wg-surface); color: var(--wg-text); }
  .bar button:disabled { opacity: .45; cursor: default; }
  .save:not(:disabled) { color: var(--wg-accent-3); }
  .cm { flex: 1; min-height: 0; }
  .cm.hidden { display: none; }
  .media { flex: 1; min-height: 0; display: flex; align-items: center; justify-content: center; padding: 12px; overflow: auto;
    background: repeating-conic-gradient(color-mix(in srgb, var(--wg-code-line) 60%, transparent) 0 25%, transparent 0 50%) 0 0 / 16px 16px; }
  .media img { max-width: 100%; max-height: 100%; object-fit: contain; }
  .media video { max-width: 100%; max-height: 100%; }
  .media audio { width: min(480px, 100%); }
  .media iframe { width: 100%; height: 100%; border: 0; background: #fff; }
  .hint { margin: 10px; color: var(--wg-faint); }
  .center { margin: auto; text-align: center; padding: 16px; }
  @media (max-width: 640px) { .ed { grid-template-columns: 1fr; grid-template-rows: 35% 1fr; } .files { border-right: 0; border-bottom: 1px solid var(--wg-code-line); } .bar button { padding: 0 6px; } }
</style>
