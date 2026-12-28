import { t } from './i18n.svelte.js';

export class ApiError extends Error {
  constructor(message, status) {
    super(message);
    this.status = status;
  }
}

function parseRoute() {
  const parts = location.pathname
    .split('/')
    .filter(Boolean)
    .map((part) => {
      try {
        return decodeURIComponent(part);
      } catch {
        return part;
      }
    });
  const full = location.pathname + location.search;
  if (parts.length === 0) return { name: 'home', full };
  if (parts[0] === 'updates') return { name: 'updates', full };
  if (parts[0] === 'update' && parts[1]) return { name: 'update', id: parts[1], full };
  if (parts[0] === 'services') return { name: 'services', full };
  if (parts[0] === 'service' && parts[1] && parts[2]) {
    if (parts[3] === 'restart') return { name: 'restart', project: parts[1], service: parts[2], full };
    return { name: 'service', project: parts[1], service: parts[2], full };
  }
  if (parts[0] === 'settings') return { name: 'settings', full };
  return { name: 'home', full };
}

export const app = $state({
  shell: { needs: 0, checked_at: null, update_at: null, csrf: null, language: null, self_update: null },
  connected: false,
  everConnected: false,
  route: parseRoute(),
  refreshTick: 0,
  toast: null,
  saved: null,
});

export function navigate(href, { replace = false } = {}) {
  const url = new URL(href, location.origin);
  if (replace) history.replaceState({}, '', url);
  else history.pushState({}, '', url);
  app.saved = null;
  app.route = parseRoute();
  if (!replace) window.scrollTo(0, 0);
}

/** Changes only the query string of the current page, without remounting it. */
export function replaceQuery(params) {
  const url = new URL(location.href);
  for (const [key, value] of Object.entries(params)) {
    if (value === null || value === undefined || value === '') url.searchParams.delete(key);
    else url.searchParams.set(key, value);
  }
  history.replaceState({}, '', url);
}

if (typeof window !== 'undefined') {
  window.addEventListener('popstate', () => {
    app.saved = null;
    app.route = parseRoute();
  });
}

async function handle(response) {
  if (response.status === 204) return null;
  const text = await response.text();
  let data = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = null;
    }
  }
  if (!response.ok) {
    const message =
      data?.error ??
      (response.status === 401 ? t('common.error.unauthorized') : t('common.error.http', { status: response.status }));
    throw new ApiError(message, response.status);
  }
  if (data?.shell) app.shell = data.shell;
  return data;
}

export async function apiGet(path) {
  const response = await fetch(path, {
    headers: { Accept: 'application/json' },
    cache: 'no-store',
  });
  return handle(response);
}

export async function apiPost(path, body) {
  const headers = { Accept: 'application/json' };
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  if (app.shell.csrf) headers['x-dozy-csrf'] = app.shell.csrf;
  const response = await fetch(path, {
    method: 'POST',
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return handle(response);
}

let refreshTimer = null;
export function triggerRefresh(delay = 80) {
  clearTimeout(refreshTimer);
  refreshTimer = setTimeout(() => {
    app.refreshTick += 1;
  }, delay);
}

let toastTimer = null;
export function toast(message, kind = 'info') {
  const id = Date.now();
  app.toast = { message, kind, id };
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    if (app.toast?.id === id) app.toast = null;
  }, 4200);
}

export function dismissToast() {
  app.toast = null;
}

export function setSaved(note = '', back = '/') {
  app.saved = { note, back };
}

export function clearSaved() {
  app.saved = null;
}

export function setTitle(text) {
  document.title = text ? `${text} · Dozy` : 'Dozy';
}

let source = null;
let retryTimer = null;
let reconnectDelay = 1500;
let streamStarted = false;

/** One EventSource for the whole app; each view refreshes when a change arrives. */
export function startStream() {
  if (streamStarted) return () => {};
  streamStarted = true;

  const connect = () => {
    clearTimeout(retryTimer);
    source = new EventSource('/api/events');
    source.onopen = () => {
      app.connected = true;
      app.everConnected = true;
      reconnectDelay = 1500;
      // Read once more on every (re)connect: a change could have landed before the stream opened.
      triggerRefresh(0);
    };
    source.addEventListener('change', () => triggerRefresh(60));
    source.onerror = () => {
      app.connected = false;
      if (source && source.readyState === EventSource.CLOSED) {
        source.close();
        source = null;
        retryTimer = setTimeout(connect, reconnectDelay);
        reconnectDelay = Math.min(reconnectDelay * 2, 10000);
      }
    };
  };

  connect();

  const onVisible = () => {
    if (document.visibilityState !== 'visible') return;
    if (!source) connect();
    else if (app.connected) triggerRefresh(0);
  };
  document.addEventListener('visibilitychange', onVisible);

  return () => {
    clearTimeout(retryTimer);
    source?.close();
    source = null;
    streamStarted = false;
    document.removeEventListener('visibilitychange', onVisible);
  };
}
