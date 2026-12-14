import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { ToastProvider } from '../contexts/ToastContext';
import { setLanguage } from '../hooks/useI18n';
import TouchpadTab from '../pages/tabs/touchpad';
import type { Hardware } from '../pages/tabs/shared';

describe('TouchpadTab confirmation honesty', () => {
  it('does not claim a setting was applied when the command has no readback result', async () => {
    setLanguage('en');
    const hw = {
      touchpad: {
        sensitivity: 'medium',
        haptics_enabled: true,
        haptics_intensity: 'medium',
        gesture_screenshot: false,
        trackpad_repress: false,
        edge_slide: true,
      },
      setTouchpadSensitivity: vi.fn().mockResolvedValue(undefined),
    } as unknown as Hardware;

    render(
      <ToastProvider>
        <TouchpadTab hw={hw} />
      </ToastProvider>,
    );
    fireEvent.click(screen.getAllByRole('button', { name: 'High' })[0]);

    expect(
      await screen.findByText(/request accepted, hardware state not verified/i),
    ).toBeInTheDocument();
  });
});
