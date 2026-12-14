import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import AboutTab from '../pages/tabs/about';
import { invoke } from '@tauri-apps/api/core';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('../components/AppUpdateBanner', () => ({ default: () => null }));
vi.mock('../components/AutoUpdateCard', () => ({ default: () => null }));

const mockedInvoke = vi.mocked(invoke);

describe('About build metadata', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockedInvoke.mockResolvedValue({
      version: '0.2.22',
      commit: 'a1b2c3d',
      build_time: '2026-12-13T10:30:00Z',
      profile: 'release',
      hash: '0123456789abcdef0123456789abcdef',
    });
  });

  it('renders the version, short commit, artifact hash and UTC build time', async () => {
    render(<AboutTab />);
    expect(await screen.findByText('a1b2c3d')).toBeInTheDocument();
    expect(screen.getByText('2026-12-13 10:30 UTC')).toBeInTheDocument();
    expect(screen.getByText('0123456789abcdef')).toBeInTheDocument();
    expect(screen.getByText('0.2.22')).toBeInTheDocument();
    expect(mockedInvoke).toHaveBeenCalledWith('get_build_metadata');
  });

  it('shows explicit unknown values when metadata is unavailable', async () => {
    mockedInvoke.mockResolvedValue({
      version: '0.2.22',
      commit: 'unknown',
      build_time: 'unknown',
      profile: 'release',
    });
    render(<AboutTab />);
    expect(await screen.findAllByText('Unknown')).toHaveLength(3);
  });
});
