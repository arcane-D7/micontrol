export interface BleFreshness {
  ageSeconds: number | null;
  stale: boolean;
  estimated: boolean;
}

export function bleFreshness(
  backendAgeSeconds: number | null | undefined,
  sampleReceivedAtMs: number | null,
  nowMs: number,
  staleAfterSeconds = 30,
): BleFreshness {
  const estimated = backendAgeSeconds == null;
  const ageSeconds = estimated
    ? sampleReceivedAtMs == null
      ? null
      : Math.max(0, Math.floor((nowMs - sampleReceivedAtMs) / 1000))
    : Math.max(0, Math.floor(backendAgeSeconds));
  return { ageSeconds, stale: ageSeconds != null && ageSeconds > staleAfterSeconds, estimated };
}
