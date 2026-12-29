// Dated deferrals journal their parameter in the reason code:
// snooze:7d, pin until 2027-01-27, pin expired 2027-01-27. Pure parsing,
// kept apart from decisions.js so it can be unit-tested without Svelte.
export function parseDeferReason(reason) {
  if (!reason) return null;
  const snooze = /^snooze:(\d+)d(?: — (.+))?$/s.exec(reason);
  if (snooze) return { key: 'decisions.reason.snooze_days', params: { count: snooze[1] }, note: snooze[2] };
  const pin = /^pin until (\d{4}-\d{2}-\d{2})(?: — (.+))?$/s.exec(reason);
  if (pin) return { key: 'decisions.reason.pin_until', params: { date: pin[1] }, note: pin[2] };
  const expired = /^pin expired (\d{4}-\d{2}-\d{2})$/.exec(reason);
  if (expired) return { key: 'decisions.reason.pin_expired', params: { date: expired[1] } };
  return null;
}
