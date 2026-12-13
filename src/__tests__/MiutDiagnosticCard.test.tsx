import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import MiutDiagnosticCard from '../components/MiutDiagnosticCard';
import { t } from '../hooks/useI18n';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

describe('MIUT diagnostics', () => {
  it('shows the raw firmware reading from the existing WMI command', async () => {
    invoke.mockResolvedValue({ mi_usage_type: 1 });
    render(<MiutDiagnosticCard />);
    expect(await screen.findByText('1')).toBeInTheDocument();
    expect(screen.getByText(t('iot.device.miutTitle'))).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith('wmi_ec_read_sensor_data');
  });
});
