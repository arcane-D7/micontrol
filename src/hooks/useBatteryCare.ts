/**
 * Battery Care (EC register 0xA4), isolated reads and writes.
 *
 * State moved to the tab parent because the status card's phase line
 * needs it: when protection is off, the limit has no effect, and the phase
 * must say "charges to 100%", not "charging to 80%".
 *
 * Does not change the `useHardware` contract; uses the same two commands that
 * `ChargingProtection` already used (`get_battery_care` / `set_battery_care`).
 */

import { useCallback, useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getUserFriendlyMessage, parseErrorResponse, type TranslateFn } from '../types/error';
import type { ChargeHoldState, ChargeLimitState } from '../types/charge';
import { t } from './useI18n';

const translate: TranslateFn = (key) => t(key as never);

export interface BatteryCareState {
  /** null until the initial read arrives or fails. */
  care: boolean | null;
  /**
   * Firmware truth (requested vs applied + reason). `null` = not read yet.
   * This prevents the card from calling a limit "paused" when it never reached
   * the controller (94% with an 80% limit).
   */
  limitState: ChargeLimitState | null;
  /**
   * Actual charge-control phase ("holding at 80", "above limit", ...).
   * Cheap: the backend reads the battery snapshot and the latest firmware
   * read-back, without WMI or elevation. `null` = not read yet.
   */
  holdState: ChargeHoldState | null;
  pending: boolean;
  error: string | null;
  setCare: (enabled: boolean) => Promise<void>;
  reload: () => Promise<void>;
}

export function useBatteryCare(): BatteryCareState {
  const [care, setCareState] = useState<boolean | null>(null);
  const [limitState, setLimitState] = useState<ChargeLimitState | null>(null);
  const [holdState, setHoldState] = useState<ChargeHoldState | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const value = await invoke<boolean>('get_battery_care');
      setCareState(Boolean(value));
      setError(null);
    } catch (e) {
      setCareState(null);
      setError(getUserFriendlyMessage(parseErrorResponse(e), translate));
    }
    try {
      // Non-fatal: without this state, the card simply does not report "paused".
      setLimitState(await invoke<ChargeLimitState>('get_charge_limit_state'));
    } catch {
      setLimitState(null);
    }
    try {
      setHoldState(await invoke<ChargeHoldState>('get_charge_hold_state'));
    } catch {
      setHoldState(null);
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  const setCare = useCallback(async (enabled: boolean) => {
    setPending(true);
    try {
      await invoke('set_battery_care', { enabled });
      setCareState(enabled);
      setError(null);
      // The write returns the confirmation read; reuse it.
      try {
        setLimitState(await invoke<ChargeLimitState>('get_charge_limit_state'));
      } catch {
        /* keep the previous state */
      }
    } catch (e) {
      const message = getUserFriendlyMessage(parseErrorResponse(e), translate);
      setError(message);
      // Reject with the friendly message so the caller can pass it through
      // `parseErrorResponse`, which accepts strings without replacing them with a generic error.
      throw message;
    } finally {
      setPending(false);
    }
  }, []);

  return { care, limitState, holdState, pending, error, setCare, reload };
}
