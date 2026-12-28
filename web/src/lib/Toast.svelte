<script>
  import { app, dismissToast } from './state.svelte.js';
</script>

{#if app.toast}
  <div class={app.toast.kind === 'error' ? 'toast bad' : 'toast'} role="status" aria-live="polite">
    <span>{app.toast.message}</span>
    <button type="button" aria-label="Fermer le message" onclick={dismissToast}>×</button>
  </div>
{/if}
