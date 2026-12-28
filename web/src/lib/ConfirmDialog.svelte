<script>
  import { onMount } from 'svelte';
  import { t } from './i18n.svelte.js';

  let { title, text, confirmLabel, onconfirm, oncancel } = $props();
  let dialog = $state();

  onMount(() => dialog?.showModal());

  function cancel(event) {
    event?.preventDefault();
    oncancel();
  }

  function backdrop(event) {
    if (event.target === dialog) cancel(event);
  }
</script>

<dialog bind:this={dialog} oncancel={cancel} onclick={backdrop}>
  <h2>{title}</h2>
  <p>{text}</p>
  <div class="btns">
    <button class="btn primary" type="button" onclick={onconfirm}>{confirmLabel}</button>
    <button class="btn" type="button" onclick={() => oncancel()}>{t('common.cancel')}</button>
  </div>
</dialog>
