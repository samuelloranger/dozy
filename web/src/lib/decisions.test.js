import { describe, expect, test } from 'bun:test';
import { parseDeferReason } from './defer-reason.js';
import viewsEn from './locales/views.en.json';
import viewsFr from './locales/views.fr.json';

describe('dated deferral reasons', () => {
  test('snooze and pin codes parse with their parameter', () => {
    expect(parseDeferReason('snooze:1d')).toEqual({
      key: 'decisions.reason.snooze_days',
      params: { count: '1' },
    });
    expect(parseDeferReason('snooze:30d').params.count).toBe('30');
    expect(parseDeferReason('snooze:7d — on holiday').note).toBe('on holiday');
    expect(parseDeferReason('pin until 2027-01-27 — freeze')).toMatchObject({ params: { date: '2027-01-27' }, note: 'freeze' });
    expect(parseDeferReason('pin until 2027-01-27')).toEqual({
      key: 'decisions.reason.pin_until',
      params: { date: '2027-01-27' },
    });
    expect(parseDeferReason('pin expired 2027-01-27').key).toBe('decisions.reason.pin_expired');
  });

  test('free-form and malformed reasons are not deferral codes', () => {
    for (const reason of ['freeze for the holidays', 'snooze:7', 'snooze:xd', 'pin until soon', '', null]) {
      expect(parseDeferReason(reason)).toBeNull();
    }
  });

  test('every defer action and reversal has an en and fr label', () => {
    for (const action of ['skip', 'unskip', 'snooze', 'unsnooze', 'pin', 'unpin']) {
      const key = `decisions.action.${action}`;
      expect(viewsEn[key], key).toBeTruthy();
      expect(viewsFr[key], key).toBeTruthy();
      expect(viewsEn[key]).not.toBe(action);
    }
  });
});
