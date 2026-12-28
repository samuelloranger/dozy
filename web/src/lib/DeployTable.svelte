<script>
  import { deployOutcome, when } from './format.js';

  let { deploys = [] } = $props();

  const rows = $derived(deploys.map((deploy) => ({ ...deploy, outcome: deployOutcome(deploy.outcome) })));
</script>

<table>
  <thead>
    <tr><th>Application</th><th>Résultat</th><th>Quand</th><th>Détail</th></tr>
  </thead>
  <tbody>
    {#each rows as row (row.name + row.at)}
      <tr>
        <td><b>{row.name}</b></td>
        <td><span class={row.outcome[0]}>{row.outcome[1]}</span></td>
        <td data-l="Quand">{when(row.at)}</td>
        <td data-l="Détail">{row.detail ?? ''}</td>
      </tr>
    {/each}
  </tbody>
</table>
