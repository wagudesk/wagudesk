<script>
  // Devices (agent/src/mqtt.rs, docs/BACKLOG.md 23): the team's MQTT
  // broker, read only, for its admins: the address (never a credential),
  // the topics listed by hand, the connection, the last messages and what
  // became of them (a task started, ignored, unexpected). Nothing shown
  // when the module is off.
  import { onMount } from 'svelte'
  import { base } from './base.js'
  import { api } from '#lib/api.js'
  import Icon from '#lib/Icon.svelte'

  let m = $state(null)
  const STATUS = { started: 'Lancée', ignored: 'Ignoré', unexpected: 'Inattendu', repeated: 'Répété', throttled: 'Trop de messages', failed: 'Échec' }
  const when = (t) => t ? new Date(t).toLocaleString('fr-CH', { dateStyle: 'short', timeStyle: 'short' }) : ''
  const taskName = (k) => k.replace(/^team:/, '').replace(/^me:[^:]+:/, '')

  onMount(async () => {
    try { m = await api.mqtt() } catch { m = null }
  })
</script>

{#if m?.on}
  <section class="card mqtt">
    <header>
      <div class="title"><h2><Icon name="plug" size={16} /> Appareils (MQTT)</h2><span class="pub">{m.broker}</span></div>
      <span class="chip" data-state={m.connected ? 'on' : 'down'}>{m.connected ? 'Connecté' : 'Déconnecté'}</span>
    </header>
    <p class="desc">Le broker de l'équipe, <strong>en lecture seule</strong> : wagudesk s'abonne aux sujets listés ci-dessous et n'envoie jamais rien aux appareils. Un message peut lancer une tâche qui écoute son sujet (<code>event: mqtt:&lt;sujet&gt;</code>) ; son contenu est traité comme une donnée, jamais comme une consigne.</p>
    {#if !m.connected && m.error}<div class="fail"><Icon name="alert" size={15} /> <span>{m.error}{m.since ? ` (depuis le ${when(m.since)})` : ''}. Nouvel essai automatique.</span></div>{/if}
    <h3>Sujets autorisés</h3>
    <ul class="topics">{#each m.topics as t (t)}<li><code>{t}</code>{#if m.refused?.includes(t)}<span class="na">refusé par le broker</span>{/if}</li>{/each}</ul>
    <p class="muted small">Au plus {m.per_min} messages par minute ; une tâche se lance au plus une fois toutes les {Math.ceil(m.cooldown_s / 60)} min. {m.tls ? 'Connexion chiffrée (TLS).' : 'Connexion locale, sans chiffrement.'} {m.password ? 'Mot de passe enregistré (jamais réaffiché).' : ''}</p>
    <h3>Derniers messages</h3>
    {#if m.log.length}
      <ul class="log">
        {#each m.log as l, i (i)}
          <li data-status={l.status}>
            <span class="st">{STATUS[l.status] ?? l.status}</span>
            <span class="at">{when(l.at)}</span>
            <code>{l.topic}</code>
            {#if l.task}<span class="task">{taskName(l.task)}</span>{/if}
            <span class="why">{l.reason}{l.count > 1 ? ` (×${l.count})` : ''}</span>
            {#if l.sample}<span class="sample">« {l.sample} »</span>{/if}
            {#if l.thread}<a href="{base}/t/{l.thread}">ouvrir</a>{/if}
          </li>
        {/each}
      </ul>
    {:else}<p class="muted small">Aucun message reçu pour l'instant.</p>{/if}
  </section>
{/if}

<style>
  .card { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 14px 16px; margin-bottom: 18px; }
  header { display: flex; align-items: flex-start; justify-content: space-between; gap: 10px; }
  .title { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 10px; min-width: 0; }
  h2 { display: flex; align-items: center; gap: 6px; font: 600 17px var(--title); margin: 0; }
  .pub { color: var(--faint); font-size: 13px; overflow-wrap: anywhere; }
  .desc { margin: 6px 0 10px; color: var(--muted); }
  h3 { font-size: 13px; font-weight: 600; margin: 10px 0 4px; }
  ul { margin: 0; padding: 0; list-style: none; font-size: 13.5px; }
  li { margin: 3px 0; overflow-wrap: anywhere; display: flex; flex-wrap: wrap; align-items: baseline; gap: 2px 8px; }
  code { font: 12px var(--mono); color: var(--accent-text); overflow-wrap: anywhere; }
  .muted { color: var(--faint); margin: 6px 0; }
  .small { font-size: 12.5px; }
  .chip { flex: none; font-size: 12px; font-weight: 600; padding: 2px 9px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip[data-state='on'] { background: var(--ok-soft); color: var(--ok); }
  .chip[data-state='down'] { background: var(--danger-soft); color: var(--danger); }
  .na { font-size: 11.5px; font-weight: 600; color: var(--danger); background: var(--danger-soft); border-radius: 6px; padding: 1px 6px; }
  .st { font-size: 11.5px; font-weight: 600; border-radius: 6px; padding: 1px 6px; background: var(--sand); color: var(--muted); }
  [data-status='started'] .st { background: var(--ok-soft); color: var(--ok); }
  [data-status='unexpected'] .st, [data-status='failed'] .st { background: var(--danger-soft); color: var(--danger); }
  .at, .why { color: var(--faint); font-size: 12.5px; }
  .task { font-size: 12.5px; }
  .sample { color: var(--muted); font-size: 12.5px; min-width: 0; }
  .fail { display: flex; align-items: flex-start; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin: 8px 0; overflow-wrap: anywhere; }
  .fail :global(svg) { flex: none; margin-top: 3px; }
</style>
