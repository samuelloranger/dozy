import { describe, expect, test } from 'bun:test';
import appEn from './locales/app.en.json';
import appFr from './locales/app.fr.json';
import viewsEn from './locales/views.en.json';
import viewsFr from './locales/views.fr.json';

const en = { ...appEn, ...viewsEn };
const fr = { ...appFr, ...viewsFr };
const params = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

describe('dictionaries', () => {
  test('en and fr have identical keys', () => {
    expect(Object.keys(fr).sort()).toEqual(Object.keys(en).sort());
  });
  test('placeholders match across locales', () => {
    for (const key of Object.keys(en)) expect(params(fr[key])).toEqual(params(en[key]));
  });
  test('no empty strings', () => {
    for (const dict of [en, fr])
      for (const [key, value] of Object.entries(dict)) expect(value.trim(), key).not.toBe('');
  });
  test('every t() key used in the web app exists', async () => {
    const used = new Set();
    const glob = new Bun.Glob('**/*.{svelte,js}');
    for await (const path of glob.scan({ cwd: new URL('..', import.meta.url).pathname })) {
      if (path.endsWith('i18n.test.js')) continue;
      const text = await Bun.file(new URL(`../${path}`, import.meta.url)).text();
      for (const match of text.matchAll(/\bt\('([^']+)'/g)) used.add(match[1]);
    }
    expect(used.size).toBeGreaterThan(100);
    for (const key of used) expect(key in en, key).toBe(true);
  });
});
