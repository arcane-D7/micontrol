import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, act, waitFor } from '@testing-library/react';
import SystemHealthCards from '../components/SystemHealthCards';
import { mockHardwareObservation } from '../mocks/tauri-api';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

function unknown(source: string) {
  return mockHardwareObservation<string>('unknown', source);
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
      cpuid_signature: unknown('CPUID signature'),
      microcode_revision: unknown('Active CPU microcode'),
      microcode_revision_raw: unknown('Raw registry revision'),
    });
  });
});

describe('SystemHealthCards', () => {
  it('renders ME and BIOS readings as unknown instead of reporting healthy values', async () => {
    render(<SystemHealthCards />);

    expect(await screen.findByText('Intel ME health')).toBeInTheDocument();
    expect(screen.getByText('BIOS and processor')).toBeInTheDocument();
    expect(screen.getByText('Health state')).toBeInTheDocument();
    expect(screen.getByText('Family, model, and stepping signature')).toBeInTheDocument();
    expect(screen.getByText('Active processor microcode')).toBeInTheDocument();
    expect(screen.getAllByText('Unknown').length).toBeGreaterThan(1);
    expect(screen.queryByText('Healthy')).not.toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith('get_me_health');
    expect(invoke).toHaveBeenCalledWith('get_bios_info');
  });
});

it('shows separate loading states until ME and BIOS resolve, then shows source and timestamp', async () => {
  let resolveMe!: (value: unknown) => void;
  let resolveBios!: (value: unknown) => void;
  invoke.mockImplementation(
    (command: string) =>
      new Promise((resolve) => {
        if (command === 'get_me_health') resolveMe = resolve;
        else resolveBios = resolve;
      }),
  );
  render(<SystemHealthCards />);

  expect(screen.getAllByText('Loading...').length).toBeGreaterThan(1);
  expect(screen.queryByText('Unknown')).not.toBeInTheDocument();

  await act(async () => {
    resolveMe({
      fw_version: { value: '21.0.2', source: 'WMI', timestamp: 'me-time', stale: false },
      health_state: unknown('WMI'),
      manageability_mode: unknown('WMI'),
      user_segment_type: unknown('WMI'),
      events: unknown('Event Log'),
      services: [],
    });
    resolveBios({
      version: { value: 'XMAPT4B0', source: 'SMBIOS', timestamp: 'bios-time', stale: false },
      release_date: unknown('SMBIOS'),
      cpuid: unknown('CPUID'),
      cpuid_signature: unknown('CPUID signature'),
      microcode_revision: unknown('Registry'),
      microcode_revision_raw: unknown('Raw registry'),
    });
  });
  expect(await screen.findByText('XMAPT4B0')).toBeInTheDocument();
  expect(screen.getByText('21.0.2')).toBeInTheDocument();
  expect(screen.getByText('SMBIOS · Observed at bios-time')).toBeInTheDocument();
});

it('shows stale status even when a stale reading has no value', async () => {
  invoke.mockImplementation((command: string) => {
    if (command === 'get_me_health') {
      return Promise.resolve({
        fw_version: mockHardwareObservation<string>('stale', 'WMI FWVersion'),
        health_state: { value: '0', source: 'WMI HealthState', timestamp: 'me-time', stale: false },
        manageability_mode: mockHardwareObservation('null'),
        user_segment_type: unknown('WMI UserSegmentType'),
        events: unknown('Event Log'),
        services: [],
      });
    }
    return Promise.resolve({
      version: unknown('WMI BIOS'),
      release_date: unknown('WMI BIOS date'),
      cpuid: unknown('WMI Processor ID'),
      cpuid_signature: unknown('CPUID signature'),
      microcode_revision: unknown('Active CPU microcode'),
      microcode_revision_raw: unknown('Raw registry revision'),
    });
  });
  render(<SystemHealthCards />);

  const firmwareRow = await screen.findByText('Firmware version');
  expect(firmwareRow.closest('.system-health-row')).toHaveTextContent('Stale');
  const healthRow = screen.getByText('Health state').closest('.system-health-row');
  expect(healthRow).toHaveTextContent('0');
  expect(healthRow).toHaveTextContent('Current');
});

it('shows Unknown only after an actual ME and BIOS request failure', async () => {
  invoke.mockRejectedValue(mockHardwareObservation('error', 'Mock ME/BIOS read'));
  render(<SystemHealthCards />);
  await waitFor(() => expect(screen.getAllByText('Unknown').length).toBeGreaterThan(1));
  expect(screen.queryByText('Loading...')).not.toBeInTheDocument();
});
