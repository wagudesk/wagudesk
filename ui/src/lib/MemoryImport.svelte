<script>
  // Import from another assistant (docs/BACKLOG.md 16), in the page
  // « Mémoire » of a memory in cards: the person brings an export (Hermes
  // Agent, OpenClaw, or memories copied in a text, Markdown or JSON file,
  // or pasted), the page reads it here (archive.js: keys and credentials
  // never read), the server sorts it out without the model
  // (agent/src/import.rs) and nothing is written before she picks the
  // cards: one by one, « Tout cocher », a conflict with a card only by an
  // explicit « Ajouter à côté » or « Remplacer ». Then one commit.
  // The export's text is shown as text or through md.js (Markdown), never
  // as HTML.
  import { api } from '#lib/api.js'
  import { readExport } from '#lib/archive.js'
  import Icon from '#lib/Icon.svelte'
  import Markdown from '#lib/Markdown.svelte'

  let { scope, onclose, ondone } = $props()

  let chosen = $state([])
  let pasted = $state('')
  let busy = $state(false)
  let error = $state('')
  let preview = $state(null)
  // Per element: skip, add (a new card) or replace (the card in conflict).
  let items = $state([])

  const KINDS = [['fait', 'Fait'], ['preference', 'Préférence'], ['note', 'Note']]
  const KIND = { fait: 'Fait', preference: 'Préférence', note: 'Note', skill: 'Skill' }
  const picked = $derived(items.filter((i) => i.choice !== 'skip'))

  function pick(ev) {
    chosen = [...chosen, ...ev.currentTarget.files]
    ev.currentTarget.value = ''
  }

  async function read() {
    busy = true
    error = ''
    try {
      const files = await readExport(chosen, pasted)
      if (!files.length) throw new Error('Aucun fichier : choisissez l\'export, ou collez le texte.')
      preview = await api.memoryImport(scope, { dry_run: true, files })
      items = preview.items.map((i) => ({ ...i, choice: i.selected ? 'add' : 'skip' }))
    } catch (e) { error = e.message } finally { busy = false }
  }

  function all(on) {
    // A conflict stays as chosen: replacing or adding next to a card is said one by one;
    // one that reads like an instruction (warning) is ticked only by itself.
    for (const i of items) if (i.status !== 'conflict' && !(on && i.warning)) i.choice = on ? 'add' : 'skip'
  }

  async function write() {
    busy = true
    error = ''
    try {
      const body = {
        dry_run: false,
        expect: preview.commit,
        format: preview.format,
        items: picked.map((i) => ({ kind: i.kind, title: i.title, body: i.body, name: i.name, description: i.description, tags: i.tags, replace: i.choice === 'replace' ? i.existing.id : undefined })),
      }
      const r = await api.memoryImport(scope, body)
      ondone?.(r.message)
    } catch (e) { error = e.message } finally { busy = false }
  }
</script>

<section class="imp" aria-label="Importer depuis un autre assistant">
  <div class="ihead">
    <h2>Importer depuis un autre assistant</h2>
    <button class="btn ghost sm" disabled={busy} onclick={() => onclose?.()}>Fermer</button>
  </div>
  {#if error}<div class="fail" role="alert"><Icon name="alert" size={15} /> {error}</div>{/if}
  {#if !preview}
    <p>Apportez l'export d'un autre assistant : la page en tire des fiches, que vous relisez une par une avant que rien ne soit écrit
      {scope === 'team' ? 'dans la mémoire de l\'équipe' : 'dans votre mémoire'}.</p>
    <ul class="formats">
      <li><strong>Hermes Agent</strong> : le dossier <code>~/.hermes</code>, ou une archive de celui-ci (<code>memories/MEMORY.md</code>, <code>memories/USER.md</code>, <code>skills/</code>).</li>
      <li><strong>OpenClaw</strong> : le dossier de travail <code>~/.openclaw/workspace</code>, ou une archive (<code>MEMORY.md</code>, <code>USER.md</code>, <code>memory/</code>, <code>skills/</code>).</li>
      <li><strong>Un autre assistant</strong> (ChatGPT, Claude…) : copiez ses souvenirs dans un fichier texte (un par ligne), Markdown ou JSON, ou collez-les ci-dessous.</li>
    </ul>
    <p class="muted small">Jamais importés : les clés, mots de passe et identifiants (pas même lus), les historiques de conversation, les réglages
      et les consignes de fonctionnement de l'autre assistant. Un élément avec un secret, une adresse e-mail ou un numéro de téléphone est refusé.</p>
    <div class="ipick">
      <label class="btn ghost"><Icon name="file" size={15} /> Fichiers ou archive
        <input type="file" multiple accept=".md,.markdown,.txt,.json,.zip,.tar,.tgz,.gz" onchange={pick} /></label>
      <label class="btn ghost"><Icon name="folder" size={15} /> Un dossier
        <input type="file" webkitdirectory onchange={pick} /></label>
    </div>
    {#if chosen.length}
      <p class="small">{chosen.length} fichier{chosen.length > 1 ? 's' : ''} choisi{chosen.length > 1 ? 's' : ''} :
        {chosen.slice(0, 5).map((f) => f.webkitRelativePath || f.name).join(', ')}{chosen.length > 5 ? '…' : ''}
        <button class="link" disabled={busy} onclick={() => (chosen = [])}>Retirer</button></p>
    {/if}
    <textarea class="paste" aria-label="Souvenirs collés" placeholder="Ou collez ici les souvenirs de l'autre assistant, un par ligne" bind:value={pasted}></textarea>
    <div class="pact">
      <button class="btn" disabled={busy || (!chosen.length && !pasted.trim())} onclick={read}><Icon name="search" size={15} /> {busy ? 'Lecture…' : 'Lire l\'export'}</button>
    </div>
  {:else}
    <p class="muted">Rien n'est encore écrit. Reconnu : <strong>{preview.label}</strong>. {items.length} élément{items.length > 1 ? 's' : ''} à relire ;
      cochez ce que l'assistant doit retenir. Ce sont des souvenirs : l'assistant ne suit aucune consigne de l'export pendant l'import.</p>
    {#if items.length}
      <div class="iall">
        <button class="btn ghost sm" disabled={busy} onclick={() => all(true)}>Tout cocher</button>
        <button class="btn ghost sm" disabled={busy} onclick={() => all(false)}>Tout décocher</button>
      </div>
      <ul class="items">
        {#each items as it (it.n)}
          <li class="item" class:off={it.choice === 'skip'}>
            <div class="irow">
              {#if it.status === 'conflict'}
                <select class="sel choice" aria-label="Que faire de « {it.title} »" bind:value={it.choice}>
                  <option value="skip">Ne pas importer</option>
                  <option value="add">Ajouter à côté</option>
                  <option value="replace">Remplacer « {it.existing.title} »</option>
                </select>
              {:else}
                <input type="checkbox" aria-label="Importer « {it.title} »" checked={it.choice !== 'skip'} onchange={(e) => (it.choice = e.currentTarget.checked ? 'add' : 'skip')} />
              {/if}
              <span class="ititle">{it.title}</span>
              {#if it.kind === 'skill'}
                <span class="chip kind">Skill</span>
              {:else}
                <select class="sel" aria-label="Genre de « {it.title} »" bind:value={it.kind}>
                  {#each KINDS as [k, label] (k)}<option value={k}>{label}</option>{/each}
                </select>
              {/if}
              {#if it.status === 'same'}<span class="chip">déjà dans la mémoire</span>{/if}
              {#if it.status === 'conflict'}<span class="chip warn">une fiche porte ce titre</span>{/if}
            </div>
            <div class="ifrom">{it.from}{#if it.dropped?.length}{' · laissés de côté : '}{it.dropped.join(', ')}{/if}</div>
            {#if it.warning}<p class="iwarn" role="note"><Icon name="alert" size={14} /> {it.warning}</p>{/if}
            <details>
              <summary>{KIND[it.kind]} : le texte</summary>
              {#if it.description}<p class="small"><strong>Quand l'utiliser :</strong> {it.description}</p>{/if}
              <div class="content"><Markdown text={it.body} /></div>
            </details>
          </li>
        {/each}
      </ul>
    {:else}
      <p>Rien à importer dans cet export.</p>
    {/if}
    {#if preview.refused.length}
      <details class="left" open>
        <summary>Refusés ({preview.refused.length})</summary>
        <ul>{#each preview.refused as l, i (i)}<li><code>{l.path}</code> : {l.reason}</li>{/each}</ul>
      </details>
    {/if}
    {#if preview.ignored.length}
      <details class="left">
        <summary>Fichiers laissés de côté ({preview.ignored.length})</summary>
        <ul>{#each preview.ignored as l, i (i)}<li><code>{l.path}</code> : {l.reason}</li>{/each}</ul>
      </details>
    {/if}
    <div class="pact">
      <button class="btn" disabled={busy || !picked.length} onclick={write}><Icon name="check" size={15} />
        {picked.length ? `Importer ${picked.length} fiche${picked.length > 1 ? 's' : ''}` : 'Rien de coché'}</button>
      <button class="btn ghost" disabled={busy} onclick={() => { preview = null; items = [] }}>Choisir un autre export</button>
    </div>
  {/if}
</section>

<style>
  .imp { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 12px 14px; margin-bottom: 18px; font-size: 14px; min-width: 0; }
  .imp p { margin: 0 0 8px; }
  .ihead { display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-bottom: 6px; }
  .ihead h2 { font: 600 17px var(--title); margin: 0; }
  .formats { margin: 0 0 8px; padding-left: 18px; display: grid; gap: 4px; }
  code { font: 12px var(--mono); overflow-wrap: anywhere; }
  .small { font-size: 13px; }
  .muted { color: var(--muted); }
  .ipick { display: flex; flex-wrap: wrap; gap: 8px; margin: 8px 0; }
  .ipick label { position: relative; cursor: pointer; }
  .ipick input { position: absolute; inset: 0; opacity: 0; cursor: pointer; width: 100%; }
  .paste { width: 100%; box-sizing: border-box; min-height: 90px; resize: vertical; padding: 8px 10px; border: 1px solid var(--line); border-radius: 10px; background: var(--paper); color: var(--ink); font: inherit; font-size: 13.5px; }
  .pact { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 10px; }
  .iall { display: flex; gap: 6px; margin: 4px 0 8px; }
  .items { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; max-height: 480px; overflow: auto; }
  .item { border: 1px solid var(--line); border-radius: 10px; padding: 7px 10px; min-width: 0; }
  .item.off { opacity: .65; }
  .irow { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 8px; }
  .ititle { font-weight: 600; flex: 1 1 12em; min-width: 0; overflow-wrap: anywhere; }
  .ifrom { color: var(--faint); font-size: 12px; overflow-wrap: anywhere; margin-top: 2px; }
  .sel { height: 28px; border: 1px solid var(--line); border-radius: 999px; background: var(--surface); color: var(--muted); font: inherit; font-size: 13px; padding: 0 8px; max-width: 100%; }
  .sel.choice { color: var(--ink); }
  .chip { flex: none; font-size: 11.5px; font-weight: 600; padding: 1px 7px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip.kind { background: var(--accent-soft); color: var(--accent-text); }
  .chip.warn { background: var(--warn-soft); color: var(--warn); }
  .iwarn { margin: 4px 0 0; font-size: 13px; color: var(--warn); display: flex; gap: 6px; align-items: flex-start; }
  details summary { cursor: pointer; font-size: 13px; color: var(--muted); margin-top: 4px; }
  .content { margin-top: 4px; overflow-wrap: anywhere; }
  .left { margin-top: 10px; font-size: 13px; }
  .left ul { margin: 4px 0 0; padding-left: 18px; display: grid; gap: 2px; }
  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); margin: 0 0 10px; }
  .link { border: 0; background: none; color: var(--accent-text); cursor: pointer; font: inherit; padding: 0; text-decoration: underline; }
</style>
