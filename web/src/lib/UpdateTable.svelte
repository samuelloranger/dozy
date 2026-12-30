<script>
  import { when } from './format.js';
  import Link from './Link.svelte';
  import Pill from './Pill.svelte';
  import RiskBadge from './RiskBadge.svelte';
  import { t } from './i18n.svelte.js';
  import { verdictLabel, verdictPillClass } from './verify.js';

  let { updates = [] } = $props();
</script>

<table>
  <thead>
    <tr><th>{t('common.service')}</th><th>{t('common.state')}</th><th>{t('common.version')}</th><th>{t('common.when')}</th></tr>
  </thead>
  <tbody>
    {#each updates as update (update.id)}
      <tr data-open="true">
        <td><b><Link href={`/update/${update.id}`}>{update.name}</Link></b></td>
        <td>
          <Pill status={update.status} />
          {#if update.verification?.verdict === 'healthy'}
            <span class="pill pos">{t('verify.verified')}</span>
          {:else if update.verification?.verdict}
            <span class={verdictPillClass(update.verification.verdict)}>{verdictLabel(update.verification.verdict)}</span>
          {/if}
          <RiskBadge risk={update.risk} />
          {#if update.status === 'snoozed' && update.defer_until}
            <span class="sub">{when(update.defer_until)}</span>
          {/if}
        </td>
        <td data-l={t('common.version')} class="mono">{update.version}</td>
        <td data-l={t('common.when')}>{when(update.applied_at)}</td>
      </tr>
    {/each}
  </tbody>
</table>
