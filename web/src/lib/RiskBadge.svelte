<script>
  import { riskBadgeText, riskPillClass, riskReasonLabel, riskRelevant } from './risk.js';

  let { risk = null, always = false } = $props();
</script>

{#if risk && (always || riskRelevant(risk))}
  <span class={riskPillClass(risk.level)} title={risk.reason ? riskReasonLabel(risk.reason) : undefined}>
    {riskBadgeText(risk)}
  </span>
{/if}
