import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import EcLogDiagnosticsCard from '../components/EcLogDiagnosticsCard';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

beforeEach(() => {
  invoke.mockReset();
});

describe('EcLogDiagnosticsCard', () => {
  it('shows the unavailable reason without inventing log values', async () => {
    invoke.mockResolvedValue({
      status: 'unavailable',
      source: 'XiaomiEcIo GETCOUNT/READPAGE',
      timestamp: null,
      reason: 'Paging unsupported by current driver.',
    });
    render(<EcLogDiagnosticsCard />);

    expect(await screen.findByText('Unavailable')).toBeInTheDocument();
    expect(screen.getByText('XiaomiEcIo GETCOUNT/READPAGE')).toBeInTheDocument();
    expect(screen.getByText('Paging unsupported by current driver.')).toBeInTheDocument();
    expect(screen.getByText('Not available')).toBeInTheDocument();
    expect(screen.queryByText(/records|rpm|%/i)).not.toBeInTheDocument();
  });

  it('shows ready status and the supplied timestamp', async () => {
    invoke.mockResolvedValue({
      status: 'available',
      source: 'XiaomiEcIo GETCOUNT/READPAGE',
      timestamp: 1797126934,
      reason: null,
    });
    render(<EcLogDiagnosticsCard />);

    expect(await screen.findByText('Available')).toBeInTheDocument();
    expect(screen.getByText('1797126934')).toBeInTheDocument();
  });
});
