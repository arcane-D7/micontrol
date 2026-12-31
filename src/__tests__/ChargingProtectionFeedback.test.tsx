import { describe, it, expect, vi } from 'vitest';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ComponentProps } from 'react';
import ChargingProtection from '../components/ChargingProtection';
import { t } from '../hooks/useI18n';

/**
 * Audit regressions 2026-11-07 §4.3 #1, #2, and #5, now tested against the POC
 * DOM (Card + Switch + Segmented), replacing the old buttons and checkbox:
 *  - one click enables protection and applies the level (never a dead click);
 *  - the card names the hardware state (96% with limit 80% = paused) and
 *    explains why;
 *  - confirmation includes the value and local time.
 */
function setup(overrides: Partial<ComponentProps<typeof ChargingProtection>> = {}) {
  const props = {
    threshold: 100,
    level: 96,
    care: false,
    carePending: false,
    onThresholdChange: vi.fn().mockResolvedValue(undefined),
    onEnableCare: vi.fn().mockResolvedValue(undefined),
    onDisableCare: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
  const utils = render(<ChargingProtection {...props} />);
  return { ...utils, props };
}

describe('ChargingProtection feedback', () => {
  it('turns protection on and applies the level in one click', async () => {
    const user = userEvent.setup();
    const { props } = setup({ care: false, threshold: 100, level: 50 });

    // No dead click: the reason is stated.
    expect(screen.getByText(t('battery.enableToChoose'))).toBeInTheDocument();

    await user.click(screen.getByRole('radio', { name: /^60%/ }));

    await waitFor(() => expect(props.onEnableCare).toHaveBeenCalledWith(60));
    expect(props.onThresholdChange).not.toHaveBeenCalled();
    // Confirmation names the value and local time.
    expect(await screen.findByText(/\d{2}:\d{2}/)).toBeInTheDocument();
  });

  it('names the paused state when the battery is above the limit AND the firmware confirms it', () => {
    setup({
      threshold: 80,
      level: 96,
      care: true,
      battery: { level: 96, is_charging: false, is_plugged: true },
      limitState: {
        requested_threshold: 80,
        hardware_threshold: 80,
        hardware_code: 1,
        applied: true,
        source: 'firmware',
        detail: null,
        last_verified_ms: Date.now(),
      },
    });

    // 96% with limit 80% used to read "AC ligado · 96%" and stop there.
    expect(
      screen.getByText(t('charging.state.paused', { level: 96, limit: 80 })),
    ).toBeInTheDocument();
    expect(screen.getByText(t('common.why'))).toBeInTheDocument();
    expect(screen.getByTestId('limit-derived')).toHaveTextContent(t('battery.limitAboveLevel'));
  });

  it('never claims "paused" when the firmware did not take the limit (the 94% bug)', () => {
    setup({
      threshold: 80,
      level: 94,
      care: true,
      battery: { level: 94, is_charging: false, is_plugged: true },
      limitState: {
        requested_threshold: 80,
        hardware_threshold: 100,
        hardware_code: 0,
        applied: false,
        source: 'firmware',
        detail: null,
        last_verified_ms: Date.now(),
      },
    });

    // Owner-reported bug: 94% with limit 80% showed "Paused at 94%". Charging
    // was never paused; the EC never received the 80% limit.
    expect(
      screen.queryByText(t('charging.state.paused', { level: 94, limit: 80 })),
    ).not.toBeInTheDocument();
    expect(screen.getByTestId('limit-not-applied')).toHaveTextContent(
      t('charging.state.notApplied', { hardware: 100, limit: 80 }),
    );
    expect(screen.getByTestId('limit-derived')).toHaveTextContent(t('battery.limitNotApplied'));
  });

  it('says it could not confirm the limit when the firmware is unreadable', () => {
    setup({
      threshold: 80,
      level: 94,
      care: true,
      battery: { level: 94, is_charging: false, is_plugged: true },
      limitState: {
        requested_threshold: 80,
        hardware_threshold: null,
        hardware_code: null,
        applied: false,
        source: 'registry',
        detail: 'WMAA read failed: Access is denied. (0x80070005)',
        last_verified_ms: null,
      },
    });

    expect(screen.getByTestId('limit-not-applied')).toHaveTextContent(
      t('charging.state.unconfirmed'),
    );
  });

  it('shows the age of the last confirmation when a cached value covers a failed read-back', () => {
    // Scenario f13: live readback failed (busy pipe + missing task), but a
    // confirmation from 4 minutes ago still describes the hardware.
    setup({
      threshold: 80,
      level: 94,
      care: true,
      battery: { level: 94, is_charging: false, is_plugged: true },
      limitState: {
        requested_threshold: 80,
        hardware_threshold: null,
        hardware_code: null,
        applied: false,
        source: 'cache',
        detail: 'charge_limit_read refused: unknown op',
        last_verified_ms: Date.now() - 4 * 60_000,
      },
    });

    expect(screen.getByTestId('limit-not-applied')).toHaveTextContent(
      t('charging.state.unconfirmedCached', { minutes: 4 }),
    );
    // Never show the old undated message when a cache entry exists.
    expect(screen.queryByText(t('charging.state.unconfirmed'))).not.toBeInTheDocument();
  });

  it('reports charging up to the limit when the level is below it', () => {
    setup({
      threshold: 80,
      level: 54,
      care: true,
      battery: { level: 54, is_charging: true, is_plugged: true },
    });

    expect(screen.getByTestId('limit-derived')).toHaveTextContent(
      t('battery.limitDerived', { limit: 80 }),
    );
  });

  it('desligar a proteção pede "sem limite" ao pai', async () => {
    const { props } = setup({ threshold: 80, level: 50, care: true });

    fireEvent.click(screen.getByRole('switch'));

    await waitFor(() => expect(props.onDisableCare).toHaveBeenCalled());
  });
});
