import test from 'node:test';
import assert from 'node:assert/strict';
import { formatRelativeTime } from './time.js';

const at = iso => Date.parse(iso);
const age = (from, to) => formatRelativeTime(at(from), at(to));

test('seconds, minutes and hours keep their short text', () => {
  assert.equal(formatRelativeTime(NaN), 'time unavailable');
  assert.equal(formatRelativeTime(0, NaN), 'time unavailable');
  assert.equal(formatRelativeTime(0, 59_999), '59s');
  assert.equal(formatRelativeTime(1000, 0), '0s');
  assert.equal(formatRelativeTime(0, 60_000), '1m');
  assert.equal(formatRelativeTime(0, 59 * 60_000 + 59_999), '59m');
  assert.equal(formatRelativeTime(0, 3_600_000), '1h 0m');
  assert.equal(formatRelativeTime(0, 23 * 3_600_000 + 59 * 60_000), '23h 59m');
});

test('a day to a week shows days, then weeks up to a month', () => {
  assert.equal(formatRelativeTime(0, 23 * 3_600_000 + 59 * 60_000 + 59_999), '23h 59m');
  assert.equal(formatRelativeTime(0, 24 * 3_600_000), '1d');
  assert.equal(age('2026-01-01T00:00:00Z', '2026-01-07T23:59:59Z'), '6d');
  assert.equal(age('2026-01-01T00:00:00Z', '2026-01-08T00:00:00Z'), '1w');
  assert.equal(age('2026-01-01T00:00:00Z', '2026-01-29T00:00:00Z'), '4w');
  assert.equal(age('2026-01-01T00:00:00Z', '2026-02-01T00:00:00Z'), '1mo 0d');
  assert.equal(formatRelativeTime(0, (320 * 60 + 10) * 60_000), '1w');
});

test('months and days show until a year', () => {
  assert.equal(age('2026-01-01T00:00:00Z', '2026-03-06T00:00:00Z'), '2mo 5d');
  assert.equal(age('2026-01-31T00:00:00Z', '2026-02-28T00:00:00Z'), '1mo 0d');
  assert.equal(age('2026-01-31T00:00:00Z', '2026-03-01T00:00:00Z'), '1mo 1d');
  assert.equal(age('2026-01-01T00:00:00Z', '2026-12-31T23:59:59Z'), '11mo 30d');
});

test('years, months and days show from a year onward', () => {
  assert.equal(age('2025-12-28T00:00:00Z', '2026-12-28T00:00:00Z'), '1y 0mo 0d');
  assert.equal(age('2025-01-15T00:00:00Z', '2026-03-20T00:00:00Z'), '1y 2mo 5d');
  assert.equal(age('2024-02-29T00:00:00Z', '2025-02-28T00:00:00Z'), '1y 0mo 0d');
  assert.equal(age('2025-01-01T00:00:00Z', '2027-02-03T00:00:00Z'), '2y 1mo 2d');
});
