<script>
  import { onMount } from 'svelte'
  import { page } from '$app/state'
  import { goto } from '$app/navigation'
  import { base } from '#lib/base.js'
  import { takeShared } from '#lib/device.js'
  import Chat from '#lib/Chat.svelte'

  // ?partage=<key>: shared from the phone (static/app-sw.js), a draft in
  // the input; the address loses the key (read once, a reload starts empty).
  let draft = $state(null)
  onMount(async () => {
    const key = page.url.searchParams.get('partage')
    if (!key) return
    let d = null
    if (key !== 'erreur') try { d = await takeShared(key) } catch {}
    draft = d ?? { lost: true }
    goto(`${base}/`, { replaceState: true, keepFocus: true, noScroll: true })
  })
</script>

<Chat {draft} />
