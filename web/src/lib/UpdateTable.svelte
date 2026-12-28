<script>
  import { when } from './format.js';
  import Link from './Link.svelte';
  import Pill from './Pill.svelte';

  let { updates = [] } = $props();
</script>

<table>
  <thead>
    <tr><th>Service</th><th>État</th><th>Version</th><th>Quand</th></tr>
  </thead>
  <tbody>
    {#each updates as update (update.id)}
      <tr data-open="true">
        <td><b><Link href={`/update/${update.id}`}>{update.name}</Link></b></td>
        <td><Pill status={update.status} /></td>
        <td data-l="Version" class="mono">{update.version}</td>
        <td data-l="Quand">{when(update.applied_at)}</td>
      </tr>
    {/each}
  </tbody>
</table>
