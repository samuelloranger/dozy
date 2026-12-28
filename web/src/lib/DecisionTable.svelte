<script>
  import { when } from './format.js';
  import { t } from './i18n.svelte.js';
  import { actionLabel, actorLabel, guardLabel, reasonLabel } from './decisions.js';
  import Link from './Link.svelte';

  let { decisions = [], showService = true } = $props();
</script>

<table>
  <thead>
    <tr>
      <th>{t('decisions.col_action')}</th>
      {#if showService}<th>{t('decisions.col_service')}</th>{/if}
      <th>{t('decisions.col_actor')}</th>
      <th>{t('decisions.col_reason')}</th>
      <th>{t('decisions.col_when')}</th>
    </tr>
  </thead>
  <tbody>
    {#each decisions as decision (decision.id)}
      <tr>
        <td><b>{actionLabel(decision.action)}</b></td>
        {#if showService}
          <td data-l={t('decisions.col_service')}>
            {#if decision.update_id}
              <Link href={`/update/${decision.update_id}`}>{decision.name ?? decision.service ?? ''}</Link>
            {:else}
              {decision.name ?? decision.service ?? ''}
            {/if}
          </td>
        {/if}
        <td data-l={t('decisions.col_actor')}>{actorLabel(decision)}</td>
        <td data-l={t('decisions.col_reason')}>
          {reasonLabel(decision.reason)}
          {#if decision.guards?.length}
            <span class="sub">
              {t('decisions.guards_overridden')}: {decision.guards.map(guardLabel).join(', ')}
            </span>
          {/if}
        </td>
        <td data-l={t('decisions.col_when')}>{when(decision.at)}</td>
      </tr>
    {/each}
  </tbody>
</table>
