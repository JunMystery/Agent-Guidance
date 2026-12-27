import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.localStorage = {
  getItem() { return 'en'; },
  setItem() {},
};

const { fmtTokens } = await import('../../js/format.js');

test('fmtTokens handles zero, nullish, and non-finite inputs', () => {
  assert.equal(fmtTokens(0), '0');
  assert.equal(fmtTokens(null), '0');
  assert.equal(fmtTokens(undefined), '0');
  assert.equal(fmtTokens(NaN), '0');
  assert.equal(fmtTokens(Infinity), '0');
  assert.equal(fmtTokens(-Infinity), '0');
});

test('fmtTokens formats small values and scales cleanly through K, M, B, and T', () => {
  assert.equal(fmtTokens(42), '42');
  assert.equal(fmtTokens(999), '999');
  assert.equal(fmtTokens(1000), '1.0K');
  assert.equal(fmtTokens(10500), '10.5K');
  assert.equal(fmtTokens(999400), '999.4K');
  assert.equal(fmtTokens(999950), '1.0M');
  assert.equal(fmtTokens(1_000_000), '1.0M');
  assert.equal(fmtTokens(7_203_485), '7.2M');
  assert.equal(fmtTokens(77_311_523), '77.3M');
  assert.equal(fmtTokens(999_950_000), '1.0B');
  assert.equal(fmtTokens(1_500_000_000), '1.5B');
  assert.equal(fmtTokens(999_950_000_000), '1.0T');
  assert.equal(fmtTokens(2_450_000_000_000), '2.5T');
});

test('fmtTokens preserves sign for negative deltas', () => {
  assert.equal(fmtTokens(-500), '-500');
  assert.equal(fmtTokens(-1500), '-1.5K');
  assert.equal(fmtTokens(-2_500_000), '-2.5M');
});
