import type { FanInfo, SystemInfo } from '../types/hardware';

export interface ObservedPerformanceSnapshot {
  cpu_temp_celsius: number;
  gpu_temp_celsius: number;
  tdp_watts: number | null;
  cpu_usage: number;
  gpu_usage: number;
}

/** Return null unless every required live sample is genuinely observable. */
export function getObservedPerformanceSnapshot(
  fan: FanInfo | null,
  system: SystemInfo | null,
): ObservedPerformanceSnapshot | null {
  if (
    fan == null ||
    system == null ||
    fan.temp_source === 'unavailable' ||
    fan.cpu_temp_celsius == null ||
    fan.gpu_temp_celsius == null ||
    !Number.isFinite(fan.cpu_temp_celsius) ||
    !Number.isFinite(fan.gpu_temp_celsius) ||
    !Number.isFinite(system.cpu_usage) ||
    !Number.isFinite(system.gpu_usage)
  ) {
    return null;
  }

  return {
    cpu_temp_celsius: fan.cpu_temp_celsius,
    gpu_temp_celsius: fan.gpu_temp_celsius,
    tdp_watts: fan.tdp_watts,
    cpu_usage: system.cpu_usage,
    gpu_usage: system.gpu_usage,
  };
}
