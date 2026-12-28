<script>
  import { navigate } from './state.svelte.js';

  let { href, class: cls = '', current = false, title = undefined, children } = $props();

  function follow(event) {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    navigate(href);
  }
</script>

<a {href} class={cls} aria-current={current ? 'page' : undefined} {title} onclick={follow}>
  {@render children()}
</a>
