<script>
  let { message = 'Erreur inconnue.', retry = undefined } = $props();
</script>

<div class="stack">
  <div class="empty" role="alert">
    <b>Impossible de charger cette page</b>
    {message}
    {#if retry}
      <div class="more"><button class="btn" type="button" onclick={retry}>Réessayer</button></div>
    {/if}
  </div>
</div>
