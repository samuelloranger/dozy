<script>
  // Shown only once something differs from what is saved.
  import { t } from './i18n.svelte.js';

  let { dirty, saving, onrevert } = $props();
</script>

{#if dirty || saving}
  <div class="btns">
    <button class="btn primary" type="submit" disabled={saving}>
      {#if saving}{t('settings.saving')}{:else}{t('settings.save')}{/if}
    </button>
    <button class="btn" type="button" disabled={saving} onclick={onrevert}>{t('common.cancel')}</button>
  </div>
{/if}
