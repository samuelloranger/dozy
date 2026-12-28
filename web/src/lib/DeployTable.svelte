<script>
  import { deployOutcome, when } from './format.js';
  import { t } from './i18n.svelte.js';

  let { deploys = [] } = $props();

  const rows = $derived(deploys.map((deploy) => ({ ...deploy, outcome: deployOutcome(deploy.outcome) })));
</script>

<table>
  <thead>
    <tr><th>{t('common.deploy.application')}</th><th>{t('common.deploy.result')}</th><th>{t('common.when')}</th><th>{t('common.detail')}</th></tr>
  </thead>
  <tbody>
    {#each rows as row (row.name + row.at)}
      <tr>
        <td><b>{row.name}</b></td>
        <td><span class={row.outcome[0]}>{row.outcome[1]}</span></td>
        <td data-l={t('common.when')}>{when(row.at)}</td>
        <td data-l={t('common.detail')}>{row.detail ?? ''}</td>
      </tr>
    {/each}
  </tbody>
</table>
