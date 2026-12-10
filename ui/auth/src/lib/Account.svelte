<script>
  import { initial } from './fmt.js'
  let { name = '', email } = $props()
  const who = $derived(name || email)
</script>

<div class="account">
  <div class="avatar" aria-hidden="true">{initial(who)}</div>
  <div class="who"><b>{who}</b>{#if name}<span>{email}</span>{/if}</div>
</div>
