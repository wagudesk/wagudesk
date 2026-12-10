<script>
  // A row to a team's chat, its page, or the superadmin page.
  import Icon from '#lib/Icon.svelte'
  import { initial } from './fmt.js'
  let { href, name, sub, icon = null, kind = '', reload = false } = $props()
</script>

<a class="tl {kind}" {href} data-sveltekit-reload={reload ? '' : undefined}>
  <span class="ini" aria-hidden="true">{#if icon}<Icon name={icon} />{:else}{initial(name)}{/if}</span>
  <span class="txt"><b>{name}</b><span>{sub}</span></span>
  <span class="go"><Icon name="send" /></span>
</a>
