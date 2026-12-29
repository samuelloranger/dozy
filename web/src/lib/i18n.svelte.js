// Lightweight i18n: static JSON dictionaries, no dependency, no async loading.
// The Rust binary embeds one script; svelte-i18n's lazy loaders would fight that,
// and two locales do not need ICU. Dictionaries are flat key -> string with
// {param} interpolation. English is the default; French is a full translation.
import appEn from './locales/app.en.json';
import appFr from './locales/app.fr.json';
import viewsEn from './locales/views.en.json';
import viewsFr from './locales/views.fr.json';

const dictionaries = {
  en: { ...appEn, ...viewsEn },
  fr: { ...appFr, ...viewsFr },
};

// The server renders <html lang="…"> from the same setting, so the first
// paint is already in the right language; the API shell then confirms it.
const initial =
  typeof document !== 'undefined' && document.documentElement.lang.startsWith('fr') ? 'fr' : 'en';

export const i18n = $state({ locale: initial });

export function setLocale(value) {
  const next = value === 'fr' ? 'fr' : 'en';
  if (i18n.locale !== next) i18n.locale = next;
  if (typeof document !== 'undefined') document.documentElement.lang = next;
}

// `<key>_one` holds the singular of a counted string; French also uses it for zero.
export function t(key, params = {}) {
  const count = Number(params.count);
  const singular = count === 1 || (count === 0 && i18n.locale === 'fr');
  const one = singular ? `${key}_one` : key;
  const template = dictionaries[i18n.locale][one] ?? dictionaries[i18n.locale][key] ?? dictionaries.en[key] ?? key;
  return template.replace(/\{(\w+)\}/g, (_, name) =>
    params[name] === undefined ? `{${name}}` : String(params[name]),
  );
}

/** BCP-47 tag for Intl date/number formatting. */
export function localeTag() {
  return i18n.locale === 'fr' ? 'fr-CA' : 'en-CA';
}
