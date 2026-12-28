// Web Push from the settings page: permission, subscription and the server's device list.
import { apiGet, apiPost } from './state.svelte.js';
import { t } from './i18n.svelte.js';

const STANDALONE = '(display-mode: standalone)';

/** What this browser can do, and whether iOS first needs Dozy on the Home Screen. */
export function environment() {
  const ua = navigator.userAgent || '';
  const ios = /iPad|iPhone|iPod/.test(ua) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
  const standalone = window.navigator.standalone === true || window.matchMedia(STANDALONE).matches;
  const supported = Boolean(
    window.isSecureContext &&
      'serviceWorker' in navigator &&
      'PushManager' in window &&
      'Notification' in window,
  );
  return { ios, standalone, supported, install: ios && !standalone };
}

function urlBase64ToUint8Array(value) {
  const padded = (value + '='.repeat((4 - (value.length % 4)) % 4)).replace(/-/g, '+').replace(/_/g, '/');
  const raw = atob(padded);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

function sameKey(a, b) {
  if (!a || !b || a.byteLength !== b.byteLength) return false;
  const left = new Uint8Array(a);
  const right = new Uint8Array(b);
  for (let i = 0; i < left.length; i++) if (left[i] !== right[i]) return false;
  return true;
}

async function registration() {
  if (!('serviceWorker' in navigator)) return null;
  const existing = await navigator.serviceWorker.getRegistration();
  if (existing) return existing;
  await navigator.serviceWorker.register('/sw.js');
  return navigator.serviceWorker.ready;
}

async function device() {
  const permission = 'Notification' in window ? Notification.permission : 'unsupported';
  if (!('serviceWorker' in navigator) || !('PushManager' in window)) return { permission, subscription: null };
  try {
    const reg = await registration();
    if (!reg) return { permission, subscription: null };
    return { permission, subscription: await reg.pushManager.getSubscription() };
  } catch {
    return { permission, subscription: null };
  }
}

async function subscribeWithKey(key) {
  const reg = await registration();
  if (!reg) throw new Error(t('settings.push.error.noServiceWorker'));
  let subscription = await reg.pushManager.getSubscription();
  if (subscription?.options?.applicationServerKey && !sameKey(subscription.options.applicationServerKey, key)) {
    await subscription.unsubscribe();
    subscription = null;
  }
  if (!subscription) {
    subscription = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
  }
  return subscription;
}

async function postSubscription(subscription) {
  const json = subscription.toJSON();
  if (!json?.endpoint || !json.keys?.p256dh || !json.keys?.auth) {
    throw new Error(t('settings.push.error.noKeys'));
  }
  return apiPost('/api/push/subscribe', {
    endpoint: json.endpoint,
    keys: { p256dh: json.keys.p256dh, auth: json.keys.auth },
  });
}

/** Checks the device, and quietly re-registers an existing subscription with Dozy. */
export async function sync(key) {
  const current = await device();
  const result = { permission: current.permission, subscribed: Boolean(current.subscription), status: null };
  if (current.permission !== 'granted' || !current.subscription || !key) return result;
  let subscription = current.subscription;
  const bytes = urlBase64ToUint8Array(key);
  if (subscription.options?.applicationServerKey && !sameKey(subscription.options.applicationServerKey, bytes)) {
    // The server's VAPID key changed (a restored or reset database): the old endpoint cannot decrypt.
    await subscription.unsubscribe();
    subscription = await subscribeWithKey(bytes);
  }
  result.status = await postSubscription(subscription);
  result.subscribed = true;
  return result;
}

/**
 * Asks permission and subscribes this device. Call directly from the click handler: iOS only
 * shows the permission dialog when `requestPermission()` runs before any other await.
 */
export async function enable(key) {
  const permission = await Notification.requestPermission();
  if (permission !== 'granted') {
    return { permission, subscribed: false, status: null };
  }
  const serverKey = key || (await apiGet('/api/push')).key;
  const subscription = await subscribeWithKey(urlBase64ToUint8Array(serverKey));
  const status = await postSubscription(subscription);
  return { permission, subscribed: true, status };
}

export async function disable() {
  const current = await device();
  let status = null;
  if (current.subscription) {
    const { endpoint } = current.subscription;
    await current.subscription.unsubscribe();
    status = await apiPost('/api/push/unsubscribe', { endpoint });
  }
  return { permission: current.permission, subscribed: false, status };
}

export async function test() {
  return apiPost('/api/push/test');
}
