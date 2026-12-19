<script>
  // « Accès API » (agent/src/tokens.rs, docs/BACKLOG.md 19): my personal
  // tokens, to drive my own conversations from a terminal or a script
  // (scripts/wgd-chat). Made here, shown once, revoked here; only their
  // hash stays on the server. A token does what I can do in my
  // conversations, nothing an admin page offers. Made and revoked: in the
  // journal of sensitive actions.
  import { onMount } from 'svelte'
  import { api } from '#lib/api.js'
  import { base } from '#lib/base.js'
  import Icon from '#lib/Icon.svelte'

  let data = $state(null)
  let error = $state('')
  let busy = $state('')
  let name = $state('')
  let days = $state(30)
  // The token just made: shown until the page is left or it is hidden.
  let made = $state(null)
  let copied = $state(false)

  const DAYS = [[7, '7 jours'], [30, '30 jours'], [90, '90 jours']]
  const STATE = { active: 'Actif', expired: 'Expiré', revoked: 'Révoqué' }

  const load = async () => { data = await api.tokens() }
  onMount(async () => {
    try { await load() } catch (e) { error = e.message }
  })

  async function create() {
    busy = 'new'
    error = ''
    copied = false
    try {
      made = await api.tokenCreate(name.trim(), Number(days))
      name = ''
      await load()
    } catch (e) { error = e.message } finally { busy = '' }
  }

  async function revoke(t) {
    if (!confirm(`Révoquer « ${t.name} » ? Les scripts qui l'utilisent ne pourront plus rien faire.`)) return
    busy = t.id
    error = ''
    try {
      await api.tokenRevoke(t.id)
      if (made?.id === t.id) made = null
      await load()
    } catch (e) { error = e.message } finally { busy = '' }
  }

  async function copy() {
    try { await navigator.clipboard.writeText(made.token); copied = true } catch { copied = false }
  }

  const when = (t) => t ? new Date(t).toLocaleDateString('fr-CH', { day: 'numeric', month: 'long', year: 'numeric' }) : ''
  const origin = typeof location === 'undefined' ? '' : location.origin
</script>

<div class="page">
  <div class="col">
    <h1><Icon name="lock" size={22} /> Accès API</h1>
    <p class="lead">Un jeton personnel permet de suivre et de piloter <strong>vos</strong> conversations depuis un terminal ou un script : envoyer un message, lire la réponse, répondre à une confirmation, voir vos tâches. Il fait ce que vous pouvez faire dans vos conversations, rien de plus, et jamais ce que proposent les pages d'administration.</p>
    <p class="lead journal-link">La création et la révocation d'un jeton sont dans <a href="{base}/activite?vue=journal&type=api">le journal des actions sensibles</a>.</p>
    {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
    {#if !data && !error}
      <p class="muted">Chargement…</p>
    {:else if data}
      {#if made}
        <section class="made">
          <h2>Votre nouveau jeton « {made.name} »</h2>
          <p class="warn"><Icon name="alert" size={15} /> Copiez-le maintenant : il ne sera plus affiché. Gardez-le comme un mot de passe.</p>
          <div class="token">
            <code>{made.token}</code>
            <button class="btn small" onclick={copy}>{copied ? 'Copié' : 'Copier'}</button>
          </div>
          <p class="muted">Dans un terminal : <code>export WGD_URL={origin} WGD_TOKEN=…</code> puis <code>scripts/wgd-chat send "Bonjour"</code>.</p>
          <button class="btn ghost small" onclick={() => (made = null)}>C'est noté, masquer</button>
        </section>
      {/if}
      <section>
        <h2>Créer un jeton</h2>
        <form class="new" onsubmit={(e) => { e.preventDefault(); create() }}>
          <label><span>Nom (pour le reconnaître)</span><input type="text" maxlength="60" bind:value={name} placeholder="Terminal du bureau" /></label>
          <label><span>Valable</span><select bind:value={days}>{#each DAYS as [v, t] (v)}<option value={v}>{t}</option>{/each}</select></label>
          <button class="btn" type="submit" disabled={!!busy || !name.trim()}>{busy === 'new' ? '…' : 'Créer'}</button>
        </form>
      </section>
      <section>
        <h2>Vos jetons</h2>
        <ul>
          {#each data.tokens as t (t.id)}
            <li class:on={t.state === 'active'}>
              <div class="what">
                <span class="name">{t.name} <span class="hint">…{t.hint}</span></span>
                <span class="desc">Créé le {when(t.created_at)} · {t.state === 'active' ? `expire le ${when(t.expires_at)}` : t.state === 'expired' ? `expiré le ${when(t.expires_at)}` : `révoqué le ${when(t.revoked_at)}${t.revoked_by === 'départ' ? ' (départ de l\'équipe)' : ''}`}</span>
                <span class="desc">{t.last_used_at ? `Dernière utilisation le ${when(t.last_used_at)}` : 'Jamais utilisé'}</span>
              </div>
              <span class="state">{STATE[t.state] ?? t.state}</span>
              {#if t.state === 'active'}<button class="btn danger small" disabled={!!busy} onclick={() => revoke(t)}>{busy === t.id ? '…' : 'Révoquer'}</button>{/if}
            </li>
          {:else}
            <li class="none">Aucun jeton.</li>
          {/each}
        </ul>
        <p class="muted small">{data.max} jetons actifs au plus, {data.days_max} jours au plus. Un jeton révoqué ou expiré ne marche plus, tout de suite.</p>
      </section>
      <details>
        <summary>Ce qu'un jeton permet</summary>
        <ul class="scope">{#each data.scope as s (s)}<li><code>{s}</code></li>{/each}</ul>
        <p class="muted small">Avec l'en-tête <code>Authorization: Bearer wgdp_…</code>, à l'adresse de ce chat. Le reste (partage, suppression, mémoire, réglages, jetons) se fait depuis les pages.</p>
      </details>
    {/if}
  </div>
</div>

<style>
  .page { flex: 1; overflow-y: auto; }
  .col { max-width: 780px; margin: 0 auto; padding: 28px 20px 40px; }
  h1 { display: flex; align-items: center; gap: 10px; font: 600 24px var(--title); margin: 0 0 6px; }
  h2 { font: 600 16px var(--title); margin: 0 0 8px; }
  .lead { color: var(--muted); margin: 0 0 22px; }
  .lead:has(+ .journal-link) { margin-bottom: 6px; }
  .journal-link { font-size: 14px; }
  section { margin-bottom: 26px; }
  .muted { color: var(--faint); font-size: 13.5px; margin: 8px 0 10px; }
  .small { font-size: 12.5px; }
  .btn.small { height: 30px; padding: 0 11px; font-size: 13px; }
  .new { display: flex; flex-wrap: wrap; align-items: flex-end; gap: 10px 12px; }
  .new label { display: flex; flex-direction: column; gap: 4px; font-size: 13.5px; }
  .new label:first-child { flex: 1 1 240px; }
  .new input, .new select { height: 36px; border: 1px solid var(--line); border-radius: 9px; background: var(--paper); color: var(--ink); padding: 0 10px; font: inherit; }
  .made { border: 1px solid var(--accent); border-radius: 12px; padding: 14px; background: var(--accent-soft); }
  .warn { display: flex; align-items: center; gap: 6px; font-size: 13.5px; color: var(--danger); margin: 0 0 10px; }
  .token { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin-bottom: 6px; }
  .token code { flex: 1 1 260px; min-width: 0; overflow-wrap: anywhere; font: 13px var(--mono); background: var(--paper); border: 1px solid var(--line); border-radius: 8px; padding: 8px 10px; user-select: all; }
  code { font: 12px var(--mono); overflow-wrap: anywhere; }
  ul { list-style: none; padding: 0; margin: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
  li { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 11px 12px; border-top: 1px solid var(--line); font-size: 14px; }
  li:first-child { border-top: 0; }
  li.none { color: var(--faint); }
  .what { display: flex; flex-direction: column; gap: 2px; flex: 1 1 260px; min-width: 0; }
  .name { font-weight: 600; overflow-wrap: anywhere; }
  .hint { font: 12px var(--mono); color: var(--faint); font-weight: 400; }
  .desc { font-size: 12.5px; color: var(--muted); }
  .state { font-size: 12px; color: var(--faint); background: var(--sand); border-radius: 6px; padding: 1px 8px; }
  li.on .state { color: var(--accent-text); background: var(--accent-soft); }
  details { font-size: 14px; }
  summary { cursor: pointer; color: var(--muted); margin-bottom: 8px; }
  .scope li { padding: 6px 12px; }
  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin-bottom: 14px; }
  @media (max-width: 640px) { .col { padding: 18px 12px 32px; } }
</style>
