import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import SystemHealthCards from '../components/SystemHealthCards';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

function unknown(source: string) {
  return { value: null, source, timestamp: '2026-12-12T12:00:00Z', stale: false };
}

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation((command: string) => {
    if (command === 'get_me_health') {
      return Promise.resolve({
        fw_version: unknown('WMI FWVersion'),
        health_state: unknown('WMI HealthState'),
        manageability_mode: unknown('WMI ManageabilityMode'),
        user_segment_type: unknown('WMI UserSegmentType'),
        events: unknown('Event Log'),
        services: ['MEIx64', 'issei', 'IshHeci', 'intcpmt', 'ipf_cpu'].map((name) => ({
          name,
          state: unknown(`SCM ${name}`),
        })),
      });
    }
    return Promise.resolve({
      version: unknown('WMI BIOS'),
      release_date: unknown('WMI BIOS date'),
      cpuid: unknown('WMI Processor ID'),
      microcode_revision: unknown('Registry microcode'),
    });
  });
});

describe('SystemHealthCards', () => {
  it('renders ME and BIOS readings as unknown instead of reporting healthy values', async () => {
    render(<SystemHealthCards />);

    expect(await screen.findByText('Intel ME health')).toBeInTheDocument();
    expect(screen.getByText('BIOS and processor')).toBeInTheDocument();
    expect(screen.getByText('Health state')).toBeInTheDocument();
    expect(screen.getByText('Microcode revision')).toBeInTheDocument();
    expect(screen.getAllByText('Unknown').length).toBeGreaterThan(1);
    expect(screen.queryByText('Healthy')).not.toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith('get_me_health');
    expect(invoke).toHaveBeenCalledWith('get_bios_info');
  });
});
