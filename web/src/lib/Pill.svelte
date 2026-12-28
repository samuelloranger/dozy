<script>
  import { pill } from './format.js';

  let { status, label = undefined } = $props();
  const info = $derived(pill(status));
</script>

<span class={info[0]}>{label ?? info[1]}</span>
