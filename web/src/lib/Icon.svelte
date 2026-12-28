<script>
  let { name } = $props();

  const paths = {
    home: 'M3 18h18M6 18a6 6 0 0 1 12 0M12 5v3',
    list: 'M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01',
    box: 'M21 8 12 3 3 8v8l9 5 9-5zM3 8l9 5 9-5M12 13v8',
    gear: 'M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0M14 4v4M8 10v4M16 16v4',
    check: 'M20 6 9 17l-5-5',
    clock: 'M12 7v5l3 2M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z',
    eye: 'M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12zm10-3a3 3 0 1 0 0 6 3 3 0 0 0 0-6z',
    undo: 'M3 7v6h6M3 13a9 9 0 1 0 3-7',
    pause: 'M9 5v14M15 5v14',
    search: 'M11 11m-7 0a7 7 0 1 0 14 0a7 7 0 1 0 -14 0M21 21l-4.3-4.3',
  };
</script>

<svg class="i" viewBox="0 0 24 24" aria-hidden="true">
  <path d={paths[name] ?? paths.home} />
</svg>
