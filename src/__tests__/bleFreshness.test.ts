import { describe, expect, it } from 'vitest';
import { bleFreshness } from '../lib/bleFreshness';

describe('bleFreshness', () => {
  it('marks backend presence data stale after its last-seen age exceeds the threshold', () => {
    expect(bleFreshness(31, 1_000, 2_000)).toEqual({
      ageSeconds: 31,
      stale: true,
      estimated: false,
    });
  });

  it('uses the client sample time when the backend has no age and marks the estimate', () => {
    expect(bleFreshness(null, 1_000, 32_000)).toEqual({
      ageSeconds: 31,
      stale: true,
      estimated: true,
    });
  });
});
