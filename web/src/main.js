import { mount } from 'svelte';
import App from './App.svelte';
import { navigate } from './lib/state.svelte.js';

if ('serviceWorker' in navigator) {
  navigator.serviceWorker.register('/sw.js').catch(() => {});
  navigator.serviceWorker.addEventListener('message', (event) => {
    if (event.data?.type !== 'dozy-navigate' || typeof event.data.url !== 'string') return;
    const url = new URL(event.data.url, location.origin);
    if (url.origin === location.origin) navigate(url.pathname + url.search);
  });
}

const target = document.getElementById('app') ?? document.body.appendChild(document.createElement('div'));
target.id = 'app';
mount(App, { target });
