import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { setLanguage } from '../hooks/useI18n';
import EcrDebugPanel from '../components/EcrDebugPanel';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

beforeEach(() => {
  setLanguage('en');
  invoke.mockReset();
  invoke.mockResolvedValue({
    status: 'unavailable',
    source: 'XiaomiEcIo GETCOUNT/READPAGE',
    timestamp: null,
    reason: 'Paging unsupported by current driver.',
  });
});

describe('EC Log diagnostics', () => {
  it('only writes EC RAM after the in-app confirmation', async () => {
    render(<EcrDebugPanel />);
    const addresses = screen.getAllByLabelText('Address (hex)');
    fireEvent.change(addresses[1], { target: { value: '0xFE0B0300' } });
    fireEvent.change(screen.getByLabelText('Hex data'), { target: { value: '01' } });

    fireEvent.click(screen.getAllByRole('button', { name: 'Write' })[0]);
    expect(await screen.findByRole('alertdialog')).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith('write_iot_hex', expect.anything());

    fireEvent.click(screen.getAllByRole('button', { name: 'Write' })[1]);
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith('write_iot_hex', {
        address: '0xFE0B0300',
        hexData: '01',
      }),
    );
  });

  it('is opt-in and reports source and unavailability reason without reading on mount', async () => {
    render(<EcrDebugPanel />);
    expect(screen.getByRole('button', { name: 'Show EC Log diagnostics' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    expect(invoke).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Show EC Log diagnostics' }));
    expect(await screen.findByText('XiaomiEcIo GETCOUNT/READPAGE')).toBeInTheDocument();
    expect(screen.getByText('Paging unsupported by current driver.')).toBeInTheDocument();
    expect(screen.getByText('Unknown')).toBeInTheDocument();
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('get_ec_log_diagnostics'));
  });
});
