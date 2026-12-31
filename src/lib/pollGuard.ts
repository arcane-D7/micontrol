/**
 * PollGuard, "skip-if-pending" + exponential backoff for slow reads.
 *
 * Why: `get_fan_info` can take longer than the polling interval
 * (2 s). The old `Promise.race` abandoned the *result* but not the call,
 * so a new read started every 2 s and remained pending. Dogfood logged
 * 2,221 abandoned calls and 2,221 warnings over 74 min.
 *
 * Rules:
 *   - **one in flight**: until the previous call settles (even after it was
 *     abandoned), `run()` returns `skipped` and emits nothing;
 *   - **backoff**: a timeout multiplies the interval up to `maxBackoffMs`;
 *     a result (even `null` from a command error) resets the interval;
 *   - **no pending timers**: the timeout timer is always cleared.
 *
 * This is a state factory, not a hook, so it can be tested with fake timers.
 */

export type PollOutcome<T> =
  | { status: 'ok'; value: T }
  | { status: 'skipped' }
  | { status: 'timeout'; streak: number; retryInMs: number };

export interface PollGuardOptions {
  /** Maximum time to wait for a read before abandoning it. */
  timeoutMs: number;
  baseBackoffMs?: number;
  maxBackoffMs?: number;
  /** Called once per timeout; logging belongs to the caller, not the guard. */
  onTimeout?: (info: { streak: number; retryInMs: number }) => void;
  /** Clock injection for tests. */
  now?: () => number;
}

export interface PollGuard {
  run<T>(task: () => Promise<T>): Promise<PollOutcome<T>>;
  /** True while the last real call has not settled. */
  readonly inFlight: boolean;
  /** Number of consecutive timeouts. */
  readonly streak: number;
}

export function createPollGuard(options: PollGuardOptions): PollGuard {
  const {
    timeoutMs,
    baseBackoffMs = timeoutMs,
    maxBackoffMs = 60_000,
    onTimeout,
    now = () => Date.now(),
  } = options;

  let inFlight = false;
  let streak = 0;
  let nextAttemptAt = 0;

  const backoffFor = (s: number) => Math.min(maxBackoffMs, baseBackoffMs * 2 ** (s - 1));

  return {
    get inFlight() {
      return inFlight;
    },
    get streak() {
      return streak;
    },

    async run<T>(task: () => Promise<T>): Promise<PollOutcome<T>> {
      if (inFlight) return { status: 'skipped' };
      if (now() < nextAttemptAt) return { status: 'skipped' };

      inFlight = true;
      let timer: ReturnType<typeof setTimeout> | undefined;

      // The real call clears the flag when *it* settles, not when the
      // race ends. This distinction prevents calls from piling up.
      const call = task().then(
        (value) => {
          inFlight = false;
          return { value };
        },
        () => {
          inFlight = false;
          return { value: null as unknown as T };
        },
      );

      const timeout = new Promise<null>((resolve) => {
        timer = setTimeout(() => resolve(null), timeoutMs);
      });

      const raced = await Promise.race([call, timeout]);
      if (timer !== undefined) clearTimeout(timer);

      if (raced === null) {
        streak += 1;
        const retryInMs = backoffFor(streak);
        nextAttemptAt = now() + retryInMs;
        onTimeout?.({ streak, retryInMs });
        return { status: 'timeout', streak, retryInMs };
      }

      streak = 0;
      nextAttemptAt = 0;
      return { status: 'ok', value: raced.value };
    },
  };
}
