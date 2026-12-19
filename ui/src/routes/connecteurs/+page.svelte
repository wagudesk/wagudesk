<script>
  // Connectors (agent/src/connectors.rs, docs/BACKLOG.md 11): third-party
  // tools from wagudesk's catalogue, read only. The team's admins only (no
  // link for members, the API answers them 403: the page then says so):
  // which are on and what they read and send; an admin turns them on (after
  // reading that) or off. A credential is write only: typed here, never
  // shown back.
  import { onMount } from 'svelte'
  import { api } from '#lib/api.js'
  import Icon from '#lib/Icon.svelte'
  import MqttStatus from '#lib/MqttStatus.svelte'

  let data = $state(null)
  let error = $state('')
  // Per connector: the open activation box, its field, its checkbox, its error, busy.
  let open = $state({})
  let cred = $state({})
  let ack = $state({})
  let fail = $state({})
  let busy = $state('')

  const STATE = { on: 'Actif', off: 'Inactif', down: 'En panne' }
  const when = (t) => t ? new Date(t).toLocaleString('fr-CH', { dateStyle: 'medium', timeStyle: 'short' }) : ''

  onMount(async () => {
    try { data = await api.connectors() } catch (e) { error = e.status === 403 ? "Cette page est réservée aux admins de l'équipe." : e.message }
  })

  function put(c) {
    data = { ...data, connectors: data.connectors.map((x) => (x.id === c.id ? c : x)) }
  }

  async function act(id, fn) {
    busy = id
    fail = { ...fail, [id]: '' }
    try {
      put((await fn()).connector)
      return true
    } catch (e) {
      fail = { ...fail, [id]: e.message }
      return false
    } finally { busy = '' }
  }

  async function activate(c) {
    if (await act(c.id, () => api.connectorOn(c.id, cred[c.id], !!ack[c.id]))) {
      open = { ...open, [c.id]: false }
      cred = { ...cred, [c.id]: '' }
      ack = { ...ack, [c.id]: false }
    }
  }
</script>

<div class="page">
  <div class="col">
    <h1><Icon name="plug" size={22} /> Connecteurs</h1>
    <p class="lead">Des outils tiers que l'assistant peut consulter, choisis et vérifiés par wagudesk. Ils ne font que lire : rien n'est envoyé, publié ni modifié chez eux en votre nom.</p>
    {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
    {#if !data && !error}
      <p class="muted">Chargement…</p>
    {:else if data}
      {#each data.connectors as c (c.id)}
        <section class="card" data-id={c.id}>
          <header>
            <div class="title">
              <h2>{c.name}</h2>
              {#if c.publisher}<span class="pub">{c.publisher}</span>{/if}
            </div>
            <span class="chip" data-state={c.state}>{STATE[c.state] ?? c.state}</span>
          </header>
          <p class="desc">{c.description}</p>
          {#if c.state === 'down'}
            <div class="fail down"><Icon name="alert" size={15} /> <span>En panne depuis le {when(c.down_since)} : {c.detail}. L'assistant le sait et continue sans lui ; vérifié de nouveau toutes les 5 minutes.</span></div>
          {/if}
          <div class="grid">
            <div>
              <h3><span class="ro">Lecture seule</span> Ce qu'il permet</h3>
              <ul>{#each c.permissions as p}<li>{p}</li>{/each}</ul>
            </div>
            <div>
              <h3>Les données qui partent chez lui ({c.host})</h3>
              <ul>{#each c.data as d}<li>{d}</li>{/each}</ul>
            </div>
          </div>
          <h3>Outils approuvés</h3>
          <ul class="tools">
            {#each c.tools as t}
              <li class:absent={c.state !== 'off' && !t.listed}><code>{c.id}__{t.name}</code>{#if t.description}<span class="tdesc">{t.description}</span>{/if}{#if c.state !== 'off' && !t.listed}<span class="na">absent du serveur</span>{/if}</li>
            {/each}
          </ul>
          {#if c.dropped?.length}
            <p class="muted small">Le serveur propose aussi {c.dropped.map((d) => `« ${d} »`).join(', ')} : ignoré{c.dropped.length > 1 ? 's' : ''}, jamais montré{c.dropped.length > 1 ? 's' : ''} à l'assistant (non approuvé{c.dropped.length > 1 ? 's' : ''}).</p>
          {/if}
          {#if c.state !== 'off'}
            <p class="muted small">Activé par {c.enabled_by_name} le {when(c.enabled_at)}{#if c.checked_at}{" · "}dernière vérification le {when(c.checked_at)}{/if}{#if c.credential}{" · "}{c.credential.label} : enregistré (jamais réaffiché){/if}.</p>
          {/if}
          {#if fail[c.id]}<div class="fail"><Icon name="alert" size={15} /> {fail[c.id]}</div>{/if}
          {#if data.editable}
            {#if open[c.id]}
              <div class="activate">
                {#if c.credential}
                  <label>
                    <span>{c.credential.label}</span>
                    <input type="password" autocomplete="off" spellcheck="false" bind:value={cred[c.id]} placeholder={c.credential.set ? 'laisser vide pour garder l\'actuel' : ''} />
                    {#if c.credential.help}<small>{c.credential.help}</small>{/if}
                  </label>
                {/if}
                {#if c.state === 'off'}
                  <label class="ack"><input type="checkbox" bind:checked={ack[c.id]} /> J'ai lu ce que ce connecteur permet et les données qui partent chez lui ; l'assistant pourra l'utiliser pour tous les membres de l'équipe.</label>
                {/if}
                <div class="row">
                  <button class="btn" disabled={busy === c.id || (c.state === 'off' && !ack[c.id]) || (c.credential && !c.credential.set && !cred[c.id]?.trim())} onclick={() => activate(c)}>{c.state === 'off' ? 'Activer' : 'Enregistrer'}</button>
                  <button class="btn ghost" disabled={busy === c.id} onclick={() => (open = { ...open, [c.id]: false })}>Annuler</button>
                  {#if busy === c.id}<span class="muted">Connexion au serveur…</span>{/if}
                </div>
              </div>
            {:else}
              <div class="row">
                {#if c.state === 'off'}
                  <button class="btn" onclick={() => (open = { ...open, [c.id]: true })}><Icon name="plug" size={15} /> Activer…</button>
                {:else}
                  <button class="btn ghost" disabled={busy === c.id} onclick={() => act(c.id, () => api.connectorCheck(c.id))}><Icon name="reset" size={15} /> Vérifier</button>
                  {#if c.credential}<button class="btn ghost" disabled={busy === c.id} onclick={() => (open = { ...open, [c.id]: true })}>Changer l'identifiant</button>{/if}
                  <button class="btn danger" disabled={busy === c.id} onclick={() => act(c.id, () => api.connectorOff(c.id))}>Désactiver</button>
                {/if}
              </div>
            {/if}
          {/if}
        </section>
      {:else}
        <p class="muted">Aucun connecteur dans le catalogue pour l'instant.</p>
      {/each}
      <MqttStatus />
      <p class="muted small">Le catalogue est tenu par wagudesk : un connecteur qui n'y est pas ne peut pas être ajouté ici. Les appels ne vont pas au journal des actions sensibles (ils ne font que lire).</p>
    {/if}
  </div>
</div>

<style>
  .page { flex: 1; overflow-y: auto; }
  .col { max-width: 820px; margin: 0 auto; padding: 28px 20px 40px; }
  h1 { display: flex; align-items: center; gap: 10px; font: 600 24px var(--title); margin: 0 0 6px; }
  .lead { color: var(--muted); margin: 0 0 22px; }
  .muted { color: var(--faint); font-size: 13.5px; margin: 0 0 10px; }
  .small { font-size: 12.5px; }
  .card { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 14px 16px; margin-bottom: 18px; }
  header { display: flex; align-items: flex-start; justify-content: space-between; gap: 10px; }
  .title { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 10px; min-width: 0; }
  h2 { font: 600 17px var(--title); margin: 0; }
  .pub { color: var(--faint); font-size: 13px; }
  .desc { margin: 6px 0 10px; color: var(--muted); }
  h3 { font-size: 13px; font-weight: 600; margin: 10px 0 4px; display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .grid { display: grid; grid-template-columns: 1fr 1fr; gap: 0 18px; }
  ul { margin: 0; padding-left: 18px; font-size: 13.5px; }
  li { margin: 2px 0; overflow-wrap: anywhere; }
  .tools { list-style: none; padding: 0; }
  .tools li { display: flex; flex-wrap: wrap; align-items: baseline; gap: 2px 8px; }
  .tools li.absent { opacity: .6; }
  code { font: 12px var(--mono); color: var(--accent-text); overflow-wrap: anywhere; }
  .tdesc { color: var(--faint); font-size: 12.5px; min-width: 0; }
  .ro, .na { font-size: 11.5px; font-weight: 600; color: var(--ok); background: var(--ok-soft); border-radius: 6px; padding: 1px 6px; }
  .na { color: var(--faint); background: var(--sand); }
  .chip { flex: none; font-size: 12px; font-weight: 600; padding: 2px 9px; border-radius: 999px; background: var(--sand-2, var(--sand)); color: var(--muted); }
  .chip[data-state='on'] { background: var(--ok-soft); color: var(--ok); }
  .chip[data-state='down'] { background: var(--danger-soft); color: var(--danger); }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-top: 12px; }
  .activate { margin-top: 12px; padding-top: 12px; border-top: 1px solid var(--line); display: flex; flex-direction: column; gap: 10px; }
  .activate label { display: flex; flex-direction: column; gap: 4px; font-size: 13.5px; }
  .activate input[type='password'] { height: 36px; border: 1px solid var(--line); border-radius: 9px; background: var(--paper); color: var(--ink); padding: 0 10px; font: inherit; max-width: 420px; }
  .activate small { color: var(--faint); }
  .activate .ack { flex-direction: row; align-items: flex-start; gap: 8px; color: var(--muted); }
  .activate .row { margin-top: 0; }
  .fail { display: flex; align-items: flex-start; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin: 8px 0; overflow-wrap: anywhere; }
  .fail :global(svg) { flex: none; margin-top: 3px; }
  @media (max-width: 640px) { .col { padding: 18px 12px 32px; } .grid { grid-template-columns: 1fr; } }
</style>
