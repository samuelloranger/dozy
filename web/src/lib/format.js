export function when(at) {
  if (!at) return '';
  const date = new Date(at * 1000);
  const now = new Date();
  const hm = `${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
  const days = Math.round((dayNumber(date) - dayNumber(now)));
  if (days === 0) return hm;
  if (days === -1) return `hier ${hm}`;
  if (days === 1) return `demain ${hm}`;
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, '0');
  const d = String(date.getDate()).padStart(2, '0');
  return `${y}-${m}-${d} ${hm}`;
}

export function clock(at) {
  if (!at) return '';
  const date = new Date(at * 1000);
  return `${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
}

function dayNumber(date) {
  return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / 86400000;
}

export function word(code) {
  const words = {
    running: 'en marche',
    exited: 'arrêté',
    restarting: 'redémarre',
    created: 'créé',
    paused: 'en pause',
    dead: 'mort',
    healthy: 'en santé',
    unhealthy: 'en échec',
    starting: 'démarre',
    none: 'aucun',
    low: 'faible',
    high: 'élevé',
  };
  return words[code] ?? code ?? '';
}

export function pill(status) {
  const known = {
    ok: ['pill pos', 'Saine'],
    untested: ['pill', 'Stable, non testée'],
    watching: ['pill', 'Sous surveillance'],
    failed: ['pill neg', 'Échec'],
    stopped: ['pill', 'Arrêtée à la main'],
    superseded: ['pill', 'Remplacée'],
    pending: ['pill warn', 'Attend ton OK'],
    held: ['pill', 'Gardée en attente'],
    applying: ['pill', 'En cours'],
    rolled_back: ['pill neg', 'Revenue en arrière'],
    done: ['pill', 'Tâche terminée'],
    scheduled: ['pill', 'Prévue'],
  };
  return known[status] ?? ['pill', status ?? ''];
}

export function deployOutcome(outcome) {
  if (outcome === 'ok') return ['pill pos', 'Déployé'];
  if (outcome === 'unchanged') return ['pill warn', 'Rien n’a changé'];
  if (outcome === 'failed') return ['pill neg', 'Échec'];
  return ['pill', 'En cours'];
}

/** `projet/service` when the names differ, the shared name otherwise. */
export function nameOf(key) {
  const slash = key.indexOf('/');
  if (slash < 0) return key;
  const project = key.slice(0, slash);
  const service = key.slice(slash + 1);
  return project === service ? project : key;
}
