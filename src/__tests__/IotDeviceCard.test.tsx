import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import IotDeviceCard from '../components/IotDeviceCard';
import { t } from '../hooks/useI18n';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

describe('IotDeviceCard null fields', () => {
  beforeEach(() => {
    invoke.mockResolvedValue({
      pipe_available: true,
      status: 'degraded',
      source: 'iot-service',
      timestamp: 1_800_000_000,
      reason: 'Partial response',
      model: null,
      fw_version: null,
      bind_status: null,
      device_id: null,
      device_status: null,
      wifi_status: null,
      wifi_network_count: null,
    });
  });

  it('keeps every unavailable field visible alongside the response reason', async () => {
    render(<IotDeviceCard />);
    expect(await screen.findByText(t('iot.device.model'))).toBeInTheDocument();
    expect(screen.getAllByText(t('iot.device.unknown')).length).toBeGreaterThanOrEqual(7);
    expect(screen.getByText('Partial response')).toBeInTheDocument();
    expect(screen.getByText('iot-service')).toBeInTheDocument();
  });
});
