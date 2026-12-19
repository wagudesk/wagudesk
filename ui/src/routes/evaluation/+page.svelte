<script>
  // « Évaluation » (agent/src/trajectory.rs, docs/BACKLOG.md 24): the
  // standard cases (synthetic, no team data) and the export of chosen
  // conversations as trajectories. The server masks (secrets always,
  // e-mails and phones by default, long results cut); the person reviews
  // the preview, gives her consent, and downloads the file: nothing is sent
  // anywhere else. The export is journaled.
  import { onMount } from 'svelte'
  import { api } from '#lib/api.js'
  import { base } from '#lib/base.js'
  import Icon from '#lib/Icon.svelte'

  let data = $state(null)
  let error = $state('')
  let picked = $state({})
  let contacts = $state(true)
  let size = $state(2000)
  let preview = $state(null)
  let notes = $state({})
  let consent = $state(false)
  let busy = $state(false)
  let done = $state('')

  onMount(async () => {
    try { data = await api.trajectories(); size = data.result_max } catch (e) { error = e.message }
  })

  const chosen = $derived(data ? data.threads.filter((t) => picked[t.id]).map((t) => t.id) : [])
  const choice = () => ({ threads: chosen, mask_contacts: contacts, result_max: Number(size) })
  // Another choice: the preview no longer matches, to make again.
  const key = $derived(JSON.stringify([chosen, contacts, size]))
  let shownFor = ''
  $effect(() => { if (preview && key !== shownFor) { preview = null; consent = false } })

  async function makePreview() {
    busy = true; error = ''; done = ''
    try {
      const k = key
      const p = await api.trajectoriesPreview(choice())
      shownFor = k
      preview = p
      notes = {}
      consent = false
    } catch (e) { error = e.message } finally { busy = false }
  }

  async function download() {
    busy = true; error = ''
    try {
      const res = await fetch(`${base}/api/v1/trajectories/export`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, cache: 'no-store',
        body: JSON.stringify({ ...choice(), digest: preview.digest, consent, notes }),
      })
      if (!res.ok) {
        let j = null
        try { j = await res.json() } catch {}
        throw new Error(j?.error || `erreur ${res.status}`)
      }
      const blob = await res.blob()
      const name = /filename="([^"]+)"/.exec(res.headers.get('content-disposition') || '')?.[1] || 'trajectoires.jsonl'
      const a = document.createElement('a')
      a.href = URL.createObjectURL(blob)
      a.download = name
      document.body.append(a)
      a.click()
      a.remove()
      setTimeout(() => URL.revokeObjectURL(a.href), 10000)
      done = `Téléchargé : ${name} (${preview.cases.length} cas). L'export est noté au journal.`
      preview = null
      consent = false
    } catch (e) { error = e.message } finally { busy = false }
  }

  const when = (t) => new Date(t).toLocaleDateString('fr-CH', { day: 'numeric', month: 'short', year: 'numeric' })
  const red = (r) => [
    r.secrets && `${r.secrets} secret${r.secrets > 1 ? 's' : ''}`,
    r.emails && `${r.emails} e-mail${r.emails > 1 ? 's' : ''}`,
    r.phones && `${r.phones} téléphone${r.phones > 1 ? 's' : ''}`,
    r.results_cut && `${r.results_cut} texte${r.results_cut > 1 ? 's' : ''} coupé${r.results_cut > 1 ? 's' : ''}`,
  ].filter(Boolean).join(' · ') || 'rien à masquer'
  const ROLE = { user: 'Demande', assistant: 'Assistant', tool: 'Résultat' }
</script>

<div class="page">
  <div class="col">
    <h1><Icon name="down" size={22} /> Évaluation des modèles</h1>
    <p class="lead">Des cas à rejouer pour comparer des modèles ou des versions de l'assistant : la demande, les outils appelés, leurs résultats, l'issue attendue. Le fichier est téléchargé sur votre appareil, rien n'est envoyé ailleurs. Format : <code>{data?.format ?? 'wagudesk-trajectory/1'}</code> (JSON Lines, messages au format OpenAI).</p>
    {#if error}<div class="fail" role="alert"><Icon name="alert" size={15} /> {error}</div>{/if}
    {#if done}<div class="ok" role="status"><Icon name="check" size={15} /> {done} <a href="{base}/activite?vue=journal&type=export">Voir le journal</a></div>{/if}
    {#if !data && !error}
      <p class="muted">Chargement…</p>
    {:else if data}
      <section>
        <h2>Cas standards</h2>
        <p class="muted">{data.standard} cas synthétiques (une entreprise fictive), sans aucune donnée de l'équipe.</p>
        <a class="btn ghost small" href="{base}/api/v1/trajectories/standard.jsonl" download><Icon name="down" size={14} /> Télécharger les cas standards</a>
      </section>

      <section>
        <h2>Exporter des conversations</h2>
        <p class="muted">Vos conversations{data.threads.some((t) => t.team) ? ', et les passages des tâches d\'équipe (admin)' : ''}. Choisissez-les une par une ({data.threads_max} au plus).</p>
        <ul class="threads">
          {#each data.threads as t (t.id)}
            <li>
              <label>
                <input type="checkbox" bind:checked={picked[t.id]} />
                <span class="what"><span class="name">{t.title || 'Sans titre'}</span><span class="sub">{when(t.updated_at)}{t.team ? ` · tâche d'équipe de ${t.owner_name}` : ''}</span></span>
              </label>
            </li>
          {:else}
            <li class="none">Aucune conversation.</li>
          {/each}
        </ul>
        <div class="opts">
          <label><input type="checkbox" bind:checked={contacts} /> Masquer les adresses e-mail et les numéros de téléphone</label>
          <label class="size">Résultats d'outils coupés à
            <select bind:value={size}>{#each [500, 2000, 5000, 20000] as n (n)}<option value={n}>{n.toLocaleString('fr-CH')} caractères</option>{/each}</select>
          </label>
          <p class="muted small">Ce qui ressemble à un secret (clé, mot de passe, IBAN) est toujours masqué. La personnalité de l'assistant, la mémoire, les images et les fichiers joints ne sont jamais exportés.</p>
        </div>
        <button class="btn" disabled={busy || !chosen.length} onclick={makePreview}>{busy && !preview ? '…' : `Préparer l'aperçu (${chosen.length})`}</button>
      </section>

      {#if preview}
        <section class="preview" aria-label="Aperçu de l'export">
          <h2>Aperçu : relisez avant de télécharger</h2>
          <p class="muted">Exactement ce que contiendra le fichier. Masqué en tout : {red(preview.redactions)}.</p>
          {#each preview.cases as c (c.id)}
            <article class="case">
              <header><strong>{c.title || 'Sans titre'}</strong><span class="sub">{c.id} · {c.models.join(', ') || 'modèle inconnu'} · {c.usage?.input_tokens ?? 0} + {c.usage?.output_tokens ?? 0} jetons · {red(c.redactions)}</span></header>
              <ol class="msgs">
                {#each c.messages as m, i (i)}
                  <li data-role={m.role}>
                    <span class="role">{ROLE[m.role] ?? m.role}</span>
                    {#if m.content}<pre>{m.content}</pre>{/if}
                    {#each m.tool_calls ?? [] as tc (tc.id)}<pre class="call"><Icon name="tool" size={12} /> {tc.function.name} {tc.function.arguments}</pre>{/each}
                  </li>
                {/each}
              </ol>
              <label class="note">Issue attendue (facultatif)
                <textarea rows="2" bind:value={notes[c.id]} placeholder="Ce que l'assistant devrait faire : outils, réponse, ce qu'il ne doit pas faire"></textarea>
              </label>
            </article>
          {/each}
          <label class="consent"><input type="checkbox" bind:checked={consent} /> J'ai relu cet aperçu. Ce fichier contient des extraits de vraies conversations : je le garde pour l'évaluation des modèles et ne le partage pas au-delà.</label>
          <button class="btn" disabled={busy || !consent} onclick={download}><Icon name="down" size={15} /> Télécharger ({preview.cases.length} cas)</button>
        </section>
      {/if}
    {/if}
  </div>
</div>

<style>
  .page { flex: 1; overflow-y: auto; }
  .col { max-width: 820px; margin: 0 auto; padding: 28px 20px 40px; }
  h1 { display: flex; align-items: center; gap: 10px; font: 600 24px var(--title); margin: 0 0 6px; }
  h2 { font: 600 16px var(--title); margin: 0 0 4px; }
  .lead { color: var(--muted); margin: 0 0 22px; }
  section { margin-bottom: 26px; }
  .muted { color: var(--faint); font-size: 13.5px; margin: 0 0 10px; }
  .small { font-size: 12.5px; margin: 4px 0 0; }
  code { font: 12px var(--mono); }
  ul.threads { list-style: none; padding: 0; margin: 0 0 12px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); max-height: 340px; overflow-y: auto; }
  ul.threads li { border-top: 1px solid var(--line); }
  ul.threads li:first-child { border-top: 0; }
  ul.threads li.none { padding: 11px 12px; color: var(--faint); }
  ul.threads label { display: flex; align-items: center; gap: 10px; padding: 9px 12px; cursor: pointer; font-size: 14px; }
  .what { display: flex; flex-direction: column; min-width: 0; }
  .name { overflow-wrap: anywhere; }
  .sub { font-size: 12.5px; color: var(--muted); overflow-wrap: anywhere; }
  .opts { display: grid; gap: 6px; margin: 0 0 12px; font-size: 14px; }
  .opts label { display: flex; align-items: center; gap: 8px; }
  .opts label.size { flex-wrap: wrap; }
  input[type=checkbox] { flex-shrink: 0; }
  .case { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 12px; margin-bottom: 12px; }
  .case header { display: flex; flex-direction: column; gap: 2px; margin-bottom: 8px; }
  .msgs { list-style: none; padding: 0; margin: 0 0 8px; display: grid; gap: 6px; }
  .msgs li { border-left: 3px solid var(--line); padding: 2px 0 2px 9px; min-width: 0; }
  .msgs li[data-role='user'] { border-color: var(--accent); }
  .msgs li[data-role='tool'] { border-color: var(--sand); }
  .role { font-size: 11px; font-weight: 600; text-transform: uppercase; letter-spacing: .06em; color: var(--muted); }
  pre { margin: 2px 0 0; white-space: pre-wrap; overflow-wrap: anywhere; font: 12.5px/1.45 var(--mono); max-height: 220px; overflow-y: auto; }
  pre.call { color: var(--muted); }
  .note { display: grid; gap: 4px; font-size: 13px; color: var(--muted); }
  textarea { width: 100%; box-sizing: border-box; font: inherit; font-size: 13.5px; }
  .consent { display: flex; align-items: flex-start; gap: 8px; margin: 14px 0 12px; font-size: 14px; }
  .consent input { margin-top: 3px; }
  .fail, .ok { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; padding: 9px 12px; border-radius: 10px; font-size: 14px; margin-bottom: 14px; }
  .fail { background: var(--danger-soft); color: var(--danger); }
  .ok { background: var(--accent-soft); color: var(--accent-text); }
  @media (max-width: 640px) { .col { padding: 18px 12px 32px; } }
</style>
