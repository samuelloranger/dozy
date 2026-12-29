<script>
  // An on/off setting; the forms speak "yes" / "no".
  let { id, value = $bindable('no'), disabled = false } = $props();
</script>

<input
  {id}
  class="switch"
  type="checkbox"
  role="switch"
  {disabled}
  checked={value === 'yes'}
  onchange={(event) => (value = event.currentTarget.checked ? 'yes' : 'no')}
/>
