import assert from 'node:assert/strict';
import test from 'node:test';
import {
  DEFAULT_PAGE_SIZE,
  MAX_PAGE_SIZE,
  calculateThroughput,
  clampPageSize,
  estimateRemainingSeconds,
  pageOffset,
} from '../src/lib/workbenchMetrics.ts';
import type { ProgressSample } from '../src/lib/workbenchMetrics.ts';

const samples: ProgressSample[] = [
  { at: 1_000, rowsAnalyzed: 100 },
  { at: 3_000, rowsAnalyzed: 300 },
];

test('throughput uses elapsed milliseconds and analyzed-row delta', () => {
  assert.equal(calculateThroughput(samples), 100);
  assert.equal(
    calculateThroughput([
      { at: 0, rowsAnalyzed: 10 },
      { at: 1_000, rowsAnalyzed: 10 },
    ]),
    0,
  );
});

test('throughput rejects insufficient, unordered, and invalid samples', () => {
  assert.equal(calculateThroughput([]), null);
  assert.equal(calculateThroughput([samples[0]]), null);
  assert.equal(
    calculateThroughput([
      { at: 1_000, rowsAnalyzed: 100 },
      { at: 1_000, rowsAnalyzed: 200 },
    ]),
    null,
  );
  assert.equal(
    calculateThroughput([
      { at: 3_000, rowsAnalyzed: 300 },
      { at: 1_000, rowsAnalyzed: 100 },
    ]),
    null,
  );
  assert.equal(
    calculateThroughput([
      { at: 1_000, rowsAnalyzed: 300 },
      { at: 3_000, rowsAnalyzed: 100 },
    ]),
    null,
  );
  assert.equal(
    calculateThroughput([
      { at: Number.NaN, rowsAnalyzed: 100 },
      { at: 3_000, rowsAnalyzed: 300 },
    ]),
    null,
  );
  assert.equal(
    calculateThroughput([
      { at: 1_000, rowsAnalyzed: -1 },
      { at: 3_000, rowsAnalyzed: 300 },
    ]),
    null,
  );
});

test('remaining time uses the latest analyzed count and a positive rate', () => {
  assert.equal(estimateRemainingSeconds(samples, 1_000), 7);
  assert.equal(estimateRemainingSeconds(samples, 300), 0);
  assert.equal(estimateRemainingSeconds(samples, 299), null);
  assert.equal(estimateRemainingSeconds(samples, Number.NaN), null);
  assert.equal(estimateRemainingSeconds(samples, Number.POSITIVE_INFINITY), null);
  assert.equal(
    estimateRemainingSeconds(
      [
        { at: 0, rowsAnalyzed: 0 },
        { at: 1_000, rowsAnalyzed: 0 },
      ],
      100,
    ),
    null,
  );
  assert.equal(estimateRemainingSeconds([samples[0]], 1_000), null);
});

test('page helpers clamp sizes and calculate safe offsets', () => {
  assert.equal(clampPageSize(25), 25);
  assert.equal(clampPageSize(2.9), 2);
  assert.equal(clampPageSize(0), 1);
  assert.equal(clampPageSize(Number.NaN), DEFAULT_PAGE_SIZE);
  assert.equal(clampPageSize(MAX_PAGE_SIZE + 100), MAX_PAGE_SIZE);
  assert.equal(pageOffset(1, 50), 0);
  assert.equal(pageOffset(3, 50), 100);
  assert.equal(pageOffset(0, 50), 0);
  assert.equal(pageOffset(2, Number.NaN), 0);
});
