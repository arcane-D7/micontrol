/**
 * Overview data that no other tab already has.
 *
 * `useHardware` remains the source for *live, shared* data (CPU/GPU usage,
 * temperatures, battery, display). This hook adds data shown only by the
 * overview: machine identity, specs, NPU, memory, and storage,
 * plus three inexpensive context reads (OS Turbo, WiFi, IoT).
 *
 * Cadence: one read on mount and a refresh every 60 s. The backend command
 * (`get_overview_snapshot`) returns specs from a `OnceLock`;
 * repeated calls only reread free space and uptime, so
 * 60 s is not aggressive polling. `get_iot_device_info` takes ~3.5 s over
 * the IoT bridge and is read **once**, outside the critical path.
 *
 * Each failed read silently returns `null`: the card shows `,` and continues
 * showing the rest instead of taking down the entire overview.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { IotDeviceInfo, OverviewSnapshot } from '../types/hardware';

/** `get_os_turbo`; only the fields displayed in the overview. */
export interface OsTurboSummary {
  enabled: boolean;
  throttled_processes: number;
  power_plan: string;
}

/** `wifi_status`. */
export interface WifiSummary {
  connected: boolean;
  ssid: string | null;
  signal: number | null;
  interface: string | null;
}

/** `get_health_status`; internal service status. */
export interface ServiceHealthSummary {
  bridge: { state: string; reason?: string | null; consecutive_failures?: number } | null;
  iot: { state: string; reason?: string | null; consecutive_failures?: number } | null;
  face: { state: string; reason?: string | null; consecutive_failures?: number } | null;
  ambientSensor: { state: string; reason?: string | null; consecutive_failures?: number } | null;
}

export interface OverviewData {
  snapshot: OverviewSnapshot | null;
  osTurbo: OsTurboSummary | null;
  wifi: WifiSummary | null;
  iot: IotDeviceInfo | null;
  services: ServiceHealthSummary | null;
  /** True while the first snapshot request is in flight. */
  loading: boolean;
  /** Re-reads everything that can change (not the IoT identity). */
  refresh: () => Promise<void>;
}

const SNAPSHOT_REFRESH_MS = 60_000;

export function useOverview(): OverviewData {
  const [snapshot, setSnapshot] = useState<OverviewSnapshot | null>(null);
  const [osTurbo, setOsTurbo] = useState<OsTurboSummary | null>(null);
  const [wifi, setWifi] = useState<WifiSummary | null>(null);
  const [iot, setIot] = useState<IotDeviceInfo | null>(null);
  const [services, setServices] = useState<ServiceHealthSummary | null>(null);
  const [loading, setLoading] = useState(true);

  const mounted = useRef(true);
  const inFlight = useRef(false);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  /** One snapshot read. Coalesced: a refresh during a read is dropped. */
  const loadSnapshot = useCallback(async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    try {
      const next = await invoke<OverviewSnapshot>('get_overview_snapshot');
      if (mounted.current) setSnapshot(next);
    } catch (e) {
      console.warn('[overview] get_overview_snapshot failed:', e);
    } finally {
      inFlight.current = false;
      if (mounted.current) setLoading(false);
    }
  }, []);

  const loadContext = useCallback(async () => {
    const [turbo, wifiStatus, health] = await Promise.all([
      invoke<OsTurboSummary>('get_os_turbo').catch(() => null),
      invoke<WifiSummary>('wifi_status').catch(() => null),
      invoke<
        Record<
          string,
          { state?: string; last_error?: string | null; consecutive_failures?: number }
        >
      >('get_health_status').catch(() => null),
    ]);
    if (!mounted.current) return;
    setOsTurbo(turbo);
    setWifi(wifiStatus);
    if (health) {
      setServices({
        bridge: health.bridge
          ? {
              ...health.bridge,
              state: health.bridge.state ?? 'unknown',
              reason: health.bridge.last_error,
            }
          : null,
        iot: health.iot
          ? { ...health.iot, state: health.iot.state ?? 'unknown', reason: health.iot.last_error }
          : null,
        face: health.face
          ? {
              ...health.face,
              state: health.face.state ?? 'unknown',
              reason: health.face.last_error,
            }
          : null,
        ambientSensor: health.ambient_sensor
          ? {
              ...health.ambient_sensor,
              state: health.ambient_sensor.state ?? 'unknown',
              reason: health.ambient_sensor.last_error,
            }
          : null,
      });
    } else {
      setServices(null);
    }
  }, []);

  // IoT identity: ~3.5 s over the pipe, so it never shares the critical path.
  const loadIot = useCallback(async () => {
    try {
      const info = await invoke<IotDeviceInfo>('get_iot_device_info');
      if (mounted.current) setIot(info);
    } catch (e) {
      console.warn('[overview] get_iot_device_info failed:', e);
    }
  }, []);

  useEffect(() => {
    void loadSnapshot();
    void loadContext();
    void loadIot();
  }, [loadSnapshot, loadContext, loadIot]);

  // Free space and uptime drift; the specs do not. 60 s is enough for a summary.
  useEffect(() => {
    const id = setInterval(() => {
      if (typeof document !== 'undefined' && document.visibilityState !== 'visible') return;
      void loadSnapshot();
    }, SNAPSHOT_REFRESH_MS);
    return () => clearInterval(id);
  }, [loadSnapshot]);

  const refresh = useCallback(async () => {
    await Promise.all([loadSnapshot(), loadContext()]);
  }, [loadSnapshot, loadContext]);

  return { snapshot, osTurbo, wifi, iot, services, loading, refresh };
}
