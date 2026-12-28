import { describe, expect, test } from 'bun:test';
import { filterSortServices, matches, searchServices, searchUpdates } from './search.js';

const services = [
  { key: 'media/jellyfin', name: 'Jellyfin', image_ref: 'jellyfin/jellyfin:10.10', lane: 'ask', newer: '10.11' },
  { key: 'infra/caddy', name: 'Caddy', image_ref: 'caddy:2.9', lane: 'auto', newer: null },
  { key: 'media/immich', name: 'Immich', image_ref: 'ghcr.io/immich-app/immich:v1.2', lane: 'never', newer: null },
  { key: 'infra/café', name: 'Café', image_ref: 'cafe:latest', lane: 'ask', newer: null },
];

const updates = [
  { id: 3, key: 'media/jellyfin', name: 'Jellyfin', version: '10.11', status: 'pending', applied_at: 300 },
  { id: 2, key: 'media/jellyfin', name: 'Jellyfin', version: '10.10', status: 'ok', applied_at: 200 },
  { id: 1, key: 'infra/caddy', name: 'Caddy', version: '2.9', status: 'failed', applied_at: 100 },
];

describe('matches', () => {
  test('every term must appear, accents and case ignored', () => {
    expect(matches('cafe', ['Café'])).toBe(true);
    expect(matches('MEDIA jelly', ['media/jellyfin'])).toBe(true);
    expect(matches('media caddy', ['media/jellyfin'])).toBe(false);
    expect(matches('   ', ['anything'])).toBe(false);
  });
});

describe('global search', () => {
  test('finds services by name, key, image, lane and newer version', () => {
    expect(searchServices(services, 'jelly').map((s) => s.key)).toEqual(['media/jellyfin']);
    expect(searchServices(services, 'ghcr.io').map((s) => s.key)).toEqual(['media/immich']);
    expect(searchServices(services, 'never').map((s) => s.key)).toEqual(['media/immich']);
    expect(searchServices(services, '10.11').map((s) => s.key)).toEqual(['media/jellyfin']);
  });

  test('finds updates by status and version, newest first within a name', () => {
    expect(searchUpdates(updates, 'failed').map((u) => u.id)).toEqual([1]);
    expect(searchUpdates(updates, 'jellyfin').map((u) => u.id)).toEqual([3, 2]);
  });

  test('empty query matches nothing', () => {
    expect(searchServices(services, '')).toEqual([]);
    expect(searchUpdates(updates, ' ')).toEqual([]);
  });
});

describe('lane filter and sort', () => {
  test('filters by lane', () => {
    expect(filterSortServices(services, { lane: 'ask' }).map((s) => s.name)).toEqual(['Café', 'Jellyfin']);
    expect(filterSortServices(services, { lane: 'all' })).toHaveLength(4);
  });

  test('sorts by lane auto, ask, never, then name', () => {
    expect(filterSortServices(services, { sort: 'lane' }).map((s) => s.name)).toEqual([
      'Caddy',
      'Café',
      'Jellyfin',
      'Immich',
    ]);
  });

  test('sorts new versions first, then name', () => {
    expect(filterSortServices(services, { sort: 'newer' }).map((s) => s.name)).toEqual([
      'Jellyfin',
      'Caddy',
      'Café',
      'Immich',
    ]);
  });

  test('does not mutate the input order', () => {
    const before = services.map((s) => s.key);
    filterSortServices(services, { sort: 'lane' });
    expect(services.map((s) => s.key)).toEqual(before);
  });
});
