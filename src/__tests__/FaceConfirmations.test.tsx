import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import FaceUnlockTab from '../pages/tabs/face';
import { setLanguage } from '../hooks/useI18n';

const { invoke, listen } = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('@tauri-apps/api/event', () => ({ listen }));

beforeEach(() => {
  setLanguage('en');
  invoke.mockReset();
  listen.mockResolvedValue(() => {});
  invoke.mockImplementation(async (command: string) => {
    if (command === 'face_status') {
      return {
        service_installed: false,
        service_running: false,
        pipe_available: false,
        enrolled_profiles: 0,
        camera_available: false,
      };
    }
    if (command === 'face_get_settings') return { face_unlock_enabled: true };
    if (command === 'face_models_status') return { installed: true, staged: false };
    if (command === 'face_service_install') return { ok: true, stdout: '', stderr: '' };
    return undefined;
  });
});

describe('Face unlock confirmations', () => {
  it('installs the service only after confirming in the app', async () => {
    render(<FaceUnlockTab />);
    const installButton = await screen.findByRole('button', { name: 'Install the auth service' });

    fireEvent.click(installButton);
    expect(await screen.findByRole('alertdialog')).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith('face_service_install');

    fireEvent.click(screen.getByRole('button', { name: 'Confirm' }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('face_service_install'));
  });
});
