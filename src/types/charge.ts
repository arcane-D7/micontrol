/**
 * Mirror of `hw::charging::ChargeLimitState` (Rust).
 *
 * `requested_threshold` is what the user requested (registry);
 * `hardware_threshold` is what the firmware returned on read-back. Only with both
 * values can we report the limit accurately.
 */
export interface ChargeLimitState {
  requested_threshold: number;
  hardware_threshold: number | null;
  hardware_code: number | null;
  applied: boolean;
  /**
   * `firmware` = live read; `cache` = latest confirmation within the TTL
   * (`last_verified_ms` diz a idade); `registry` = nada lido.
   */
  source: 'firmware' | 'cache' | 'registry' | string;
  detail: string | null;
  /** When firmware was last confirmed (epoch ms); null = never. */
  last_verified_ms: number | null;
}

/**
 * Charge control phase, mirror of `hw::charging::HoldPhase`.
 *
 * The limit is a **ceiling**, not a setpoint: the EC stops charging at the limit and
 * leaves the pack there. This firmware cannot discharge, so a pack
 * above the limit stays above it (`above_limit`) until it is used.
 */
export type HoldPhase =
  'off' | 'holding' | 'above_limit' | 'charging' | 'idle' | 'on_battery' | 'drifted' | 'unknown';

/** Espelho de `hw::charging::ChargeHoldState` (Rust). */
export interface ChargeHoldState {
  phase: HoldPhase;
  level: number | null;
  limit: number;
  /** Lower bound of the "safe" band (`limit - 2`). */
  band_low: number;
  band_high: number;
  firmware_threshold: number | null;
  applied: boolean;
  charging: boolean | null;
  plugged: boolean | null;
  /** Always `false` in this firmware: no discharge path exists. */
  can_discharge: boolean;
  detail: string | null;
  verified_ms: number | null;
}
