import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import PerformanceMonitor from '../components/PerformanceMonitor';

describe('PerformanceMonitor observability', () => {
  it('does not replace an unavailable power measurement with a mode estimate', () => {
    render(
      <PerformanceMonitor
        fan={{
          mode: 'auto',
          speed_rpm: null,
          speed_percent: null,
          requested_speed_percent: 50,
          gpu_temp_celsius: null,
          cpu_temp_celsius: null,
          ambient_temp_celsius: null,
          tdp_watts: null,
          temp_source: 'unavailable',
        }}
        systemInfo={null}
        currentMode="balance"
        lastResult={null}
      />,
    );
    expect(screen.getAllByText('–').length).toBeGreaterThan(0);
    expect(screen.queryByText('~15 W')).not.toBeInTheDocument();
  });
});
