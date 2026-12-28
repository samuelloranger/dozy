<script>
  import { t } from './i18n.svelte.js';

  let { message = undefined, retry = undefined } = $props();
</script>

<div class="stack">
  <div class="empty" role="alert">
    <b>{t('common.error.loadFailed')}</b>
    {message ?? t('common.error.unknown')}
    {#if retry}
      <div class="more"><button class="btn" type="button" onclick={retry}>{t('common.retry')}</button></div>
    {/if}
  </div>
</div>
