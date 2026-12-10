<script>
  import { markdown } from './md.js'
  let { text, streaming = false } = $props()
  const html = $derived(markdown(text, streaming))

  // "Copier" on code blocks (one listener for the whole text).
  function onclick(e) {
    const b = e.target.closest?.('[data-copy]')
    if (!b) return
    const code = b.closest('.code')?.querySelector('code')?.innerText ?? ''
    navigator.clipboard?.writeText(code).then(() => {
      b.textContent = 'Copié'
      setTimeout(() => (b.textContent = 'Copier'), 1500)
    })
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="md" {onclick}>{@html html}</div>
