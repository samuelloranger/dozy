// Pure filtering for the global search: services and updates in, ranked
// matches out. Kept free of Svelte and fetch so bun can test it directly.

const norm = (value) =>
  String(value ?? '')
    .toLowerCase()
    .normalize('NFD')
    .replace(/[̀-ͯ]/g, '');

/** Every whitespace-separated term must appear somewhere in the haystack. */
export function matches(query, fields) {
  const terms = norm(query).split(/\s+/).filter(Boolean);
  if (terms.length === 0) return false;
  const haystack = norm(fields.filter(Boolean).join(' '));
  return terms.every((term) => haystack.includes(term));
}

/** Exact name first, then name prefix, then anything else; stable by name. */
function rank(query, name) {
  const q = norm(query).trim();
  const n = norm(name);
  if (n === q) return 0;
  if (n.startsWith(q)) return 1;
  if (n.includes(q)) return 2;
  return 3;
}

export function searchServices(services, query, limit = 6) {
  return (services ?? [])
    .filter((s) => matches(query, [s.name, s.key, s.image_ref, s.repo, s.lane, s.newer]))
    .sort((a, b) => rank(query, a.name) - rank(query, b.name) || a.name.localeCompare(b.name))
    .slice(0, limit);
}

export function searchUpdates(updates, query, limit = 6) {
  return (updates ?? [])
    .filter((u) => matches(query, [u.name, u.key, u.version, u.status]))
    .sort(
      (a, b) =>
        rank(query, a.name) - rank(query, b.name) || (b.applied_at ?? 0) - (a.applied_at ?? 0),
    )
    .slice(0, limit);
}

export const LANE_ORDER = { auto: 0, ask: 1, never: 2 };

/** Lane filter + sort for the Services list; unknown lanes sort last. */
export function filterSortServices(services, { lane = 'all', sort = 'name' } = {}) {
  const shown = (services ?? []).filter((s) => lane === 'all' || s.lane === lane);
  const byName = (a, b) => a.name.localeCompare(b.name);
  if (sort === 'lane') {
    shown.sort(
      (a, b) => (LANE_ORDER[a.lane] ?? 3) - (LANE_ORDER[b.lane] ?? 3) || byName(a, b),
    );
  } else if (sort === 'newer') {
    shown.sort((a, b) => Number(Boolean(b.newer)) - Number(Boolean(a.newer)) || byName(a, b));
  } else {
    shown.sort(byName);
  }
  return shown;
}
