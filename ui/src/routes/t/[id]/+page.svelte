<script>
  import { onMount, onDestroy } from 'svelte';
  import { page } from '$app/stores';
  import { api, listOf, textOf, newActionId } from '#lib/api.js';
  import { poller } from '#lib/poll.js';

  const POLL_MS = 1500;

  let threadId = '';
  let messages = [];
  let draft = '';
  let sending = false;
  let error = '';
  let raw = null;
  let stop = null;
  let scroller;

  $: pending = messages.some((m) => m.kind === 'assistant' && m.status && m.status !== 'finalized');

  async function refresh() {
    const payload = await api.timeline(threadId);
    raw = payload;
    const next = listOf(payload, 'messages', 'timeline', 'items');
    const grew = next.length !== messages.length;
    messages = next;
    if (grew) queueMicrotask(() => scroller?.scrollTo({ top: scroller.scrollHeight }));
  }

  async function send() {
    const content = draft.trim();
    if (!content || sending) return;
    sending = true;
    error = '';
    draft = '';
    const localId = `local-${Date.now()}`;
    messages = [...messages, { id: localId, kind: 'user', status: 'finalized', content }];
    try {
      await api.send(threadId, newActionId(), content);
      await refresh();
    } catch (e) {
      error = `${e.message} — ${JSON.stringify(e.payload ?? null).slice(0, 200)}`;
      draft = content;
      messages = messages.filter((m) => m.id !== localId);
    } finally {
      sending = false;
    }
  }

  function onkeydown(e) {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      send();
    }
  }

  onMount(() => {
    threadId = $page.params.id;
    stop = poller(refresh, POLL_MS, (e) => {
      error = `${e.message} — ${JSON.stringify(e.payload ?? null).slice(0, 160)}`;
    });
  });

  onDestroy(() => stop?.());
</script>

<div class="bar">
  <a class="muted" href="/">← Conversations</a>
  <span class="mono">{threadId}</span>
  {#if pending}<span class="pending">l'assistant travaille…</span>{/if}
</div>

{#if error}<p class="err">{error}</p>{/if}

<div class="thread" bind:this={scroller}>
  {#each messages as m, i (m.id ?? i)}
    <article class="msg {m.kind ?? 'assistant'}">
      <span class="who">{m.kind ?? 'assistant'}</span>
      {#if m.status && m.status !== 'finalized'}<span class="tag">{m.status}</span>{/if}
      {#if m.usage}<span class="tag usage">tokens {m.usage.total_tokens ?? '?'}</span>{/if}
      <p>{textOf(m.content)}</p>
      <details class="raw"><summary>brut</summary><pre>{JSON.stringify(m, null, 2)}</pre></details>
    </article>
  {:else}
    <p class="muted">Thread vide. Écris le premier message.</p>
  {/each}
</div>

<div class="composer">
  <textarea
    bind:value={draft}
    onkeydown={onkeydown}
    rows="2"
    placeholder="Demande quelque chose… (Entrée pour envoyer, Maj+Entrée pour un retour à la ligne)"
  ></textarea>
  <button onclick={send} disabled={sending || !draft.trim()}>{sending ? '…' : 'Envoyer'}</button>
</div>

<details class="raw">
  <summary>Réponse brute de <code>GET /threads/{threadId}/timeline</code></summary>
  <pre>{JSON.stringify(raw, null, 2)}</pre>
</details>
