import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import IshSensorDiagnosticsCard from '../components/IshSensorDiagnosticsCard';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

describe('ISH sensor diagnostics', () => {
  beforeEach(() => invoke.mockReset());

  it('does not request readings while consent is off', async () => {
    invoke.mockResolvedValue({ consent: false, sensors: [] });
    render(<IshSensorDiagnosticsCard />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('get_ish_sensor_diagnostics'));
    expect(screen.getByRole('checkbox')).not.toBeChecked();
  });

  it('shows unavailable without fabricating a sensor value', async () => {
    invoke.mockResolvedValue({
      consent: true,
      sensors: [
        {
          name: 'Accelerometer',
          status: 'unavailable',
          reason: 'not present',
          value: null,
          timestamp: null,
          source: 'Windows.Devices.Sensors',
        },
      ],
    });
    render(<IshSensorDiagnosticsCard />);
    expect(await screen.findByText(/not present/)).toBeInTheDocument();
    expect(screen.queryByText(/0/)).not.toBeInTheDocument();
  });

  it('persists consent through the explicit backend command', async () => {
    invoke
      .mockResolvedValueOnce({ consent: false, sensors: [] })
      .mockResolvedValueOnce({ consent: true, sensors: [] });
    render(<IshSensorDiagnosticsCard />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('get_ish_sensor_diagnostics'));
    fireEvent.click(screen.getByRole('checkbox'));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith('set_ish_sensor_consent', { enabled: true }),
    );
  });
});
