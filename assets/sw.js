// Dozy's service worker: static cache for the app shell and Web Push display on iOS/desktop.
const CACHE = 'dozy-v1';

self.addEventListener('install', () => {
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      for (const key of await caches.keys()) {
        if (key !== CACHE) await caches.delete(key);
      }
      await self.clients.claim();
    })(),
  );
});

self.addEventListener('fetch', (event) => {
  const request = event.request;
  if (request.method !== 'GET') return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;
  if (url.pathname.startsWith('/api/') || url.pathname === '/healthz' || url.pathname === '/sw.js') return;

  if (request.mode === 'navigate') {
    event.respondWith(
      (async () => {
        try {
          const response = await fetch(request);
          if (
            response.ok &&
            !response.redirected &&
            new URL(response.url).origin === self.location.origin &&
            (response.headers.get('content-type') || '').includes('text/html')
          ) {
            const cache = await caches.open(CACHE);
            await cache.put('/', response.clone());
          }
          return response;
        } catch {
          const cached = await caches.match('/');
          if (cached) return cached;
          return new Response('<!doctype html><html lang="__DOZY_LANG__"><meta charset="utf-8"><title>Dozy</title><p>__DOZY_OFFLINE__</p></html>', {
            status: 503,
            headers: { 'Content-Type': 'text/html; charset=utf-8' },
          });
        }
      })(),
    );
    return;
  }

  // Versioned assets never change under the same address; everything else stays network-only.
  if (url.pathname.startsWith('/assets/')) {
    event.respondWith(
      (async () => {
        const cache = await caches.open(CACHE);
        const cached = await cache.match(request);
        if (cached) return cached;
        const response = await fetch(request);
        if (response.ok && !response.redirected && new URL(response.url).origin === self.location.origin) {
          await cache.put(request, response.clone());
        }
        return response;
      })(),
    );
  }
});

self.addEventListener('push', (event) => {
  let data = {};
  try {
    data = event.data ? event.data.json() : {};
  } catch {
    try {
      data = { body: event.data ? event.data.text() : '' };
    } catch {
      data = {};
    }
  }
  const title = typeof data.title === 'string' && data.title ? data.title : 'Dozy';
  const options = {
    body: typeof data.body === 'string' ? data.body : '',
    icon: '/assets/icons/icon-192.png',
    badge: '/assets/icons/icon-192.png',
    data: { url: typeof data.url === 'string' && data.url ? data.url : '/' },
  };
  if (typeof data.tag === 'string' && data.tag) options.tag = data.tag;
  event.waitUntil(self.registration.showNotification(title, options));
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const path = (event.notification.data && event.notification.data.url) || '/';
  const target = new URL(path, self.location.origin).href;
  event.waitUntil(
    (async () => {
      const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      for (const client of windows) {
        if (new URL(client.url).origin !== self.location.origin) continue;
        await client.focus();
        try {
          if ('navigate' in client) {
            await client.navigate(target);
            return;
          }
        } catch {}
        try {
          client.postMessage({ type: 'dozy-navigate', url: target });
        } catch {}
        return;
      }
      await self.clients.openWindow(target);
    })(),
  );
});
