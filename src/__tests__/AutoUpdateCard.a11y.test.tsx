import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import AutoUpdateCard from '../components/AutoUpdateCard';
import { t } from '../hooks/useI18n';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockResolvedValue({ enabled: false, betaFeedUrl: '' }),
}));

describe('beta feed disclosure', () => {
  it('is keyboard reachable and toggles the existing feed controls with Enter and Space', async () => {
    const user = userEvent.setup();
    render(<AutoUpdateCard />);
    const disclosure = screen.getByRole('button', { name: t('about.feedReveal') });
    disclosure.focus();
    expect(disclosure).toHaveFocus();
    await user.keyboard('{Enter}');
    expect(screen.getByLabelText(t('about.feedPlaceholder'))).toBeVisible();
    await user.keyboard(' ');
    expect(disclosure).toHaveAttribute('aria-expanded', 'false');
    expect(screen.getByLabelText(t('about.feedPlaceholder'))).not.toBeVisible();
  });
});
