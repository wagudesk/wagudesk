<script>
  // The team's last change (wgd-cp): running (the page polls), or how the
  // one asked here (`asked`) ended.
  import Alert from './Alert.svelte'
  import Flash from './Flash.svelte'
  import { actionLabel, failure } from './messages.js'

  let { task, asked = null } = $props()
  const label = $derived(actionLabel(task?.action))
  const tail = $derived((task?.log ?? []).map((l) => l.trim()).filter(Boolean).slice(-4))
</script>

{#if task?.state === 'running'}
  <div class="flash run" role="status">
    <span class="spin" aria-hidden="true"></span>
    <span><b>{label} en cours…</b> La page se met à jour seule.{#if tail.length}<small class="log">{#each tail as l, i (i)}{l}<br />{/each}</small>{/if}</span>
  </div>
{:else if task?.state === 'done' && task.id === asked}
  <Flash>{label} : fait, appliqué au chat de l'équipe.</Flash>
{:else if task?.state === 'failed' && task.id === asked}
  <Alert>{label} : {failure(task.error ?? '')}</Alert>
{/if}
