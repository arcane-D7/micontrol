import { describe, expect, it } from 'vitest';
import type { FanInfo, SystemInfo } from '../types/hardware';
import { getObservedPerformanceSnapshot } from '../lib/observedPerformance';

const fan: FanInfo = {
  mode: 'auto',
  speed_rpm: null,
  speed_percent: null,
  requested_speed_percent: 50,
  gpu_temp_celsius: 40,
  cpu_temp_celsius: 45,
  ambient_temp_celsius: null,
  tdp_watts: null,
  temp_source: 'esif',
};

const system: SystemInfo = {
  cpu_name: 'CPU',
  cpu_cores: 8,
  cpu_threads: 16,
  cpu_usage: 0,
  gpu_name: 'GPU',
  gpu_usage: 0,
  vram_used_mb: 0,
  ram_total_gb: 16,
  ram_used_gb: 4,
  os_version: 'Windows',
};

describe('hasObservedPerformanceSnapshot', () => {
  it('rejects missing temperature or system samples instead of logging fallback zeros', () => {
    expect(getObservedPerformanceSnapshot(null, system)).toBeNull();
    expect(getObservedPerformanceSnapshot({ ...fan, cpu_temp_celsius: null }, system)).toBeNull();
    expect(getObservedPerformanceSnapshot({ ...fan, gpu_temp_celsius: null }, system)).toBeNull();
    expect(getObservedPerformanceSnapshot(fan, null)).toBeNull();
  });

  it('accepts observed zero utilization as a real value', () => {
    expect(getObservedPerformanceSnapshot(fan, system)).toEqual({
      cpu_temp_celsius: 45,
      gpu_temp_celsius: 40,
      tdp_watts: null,
      cpu_usage: 0,
      gpu_usage: 0,
    });
  });
});
