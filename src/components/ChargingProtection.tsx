/**
 * Battery protection, blocks 6, 7, and 8 of spec §5.3.
 *
 * Resolves RED UX-01 (dead click): when protection is off, selecting a
 * threshold **enables protection and applies the threshold** in one gesture.
 * Instead of silently using `pointer-events:none` or `opacity:.4`, the UI
 * explains why and provides a way to act.
 *
 * Resolves RED UX-09 (feedback without a delta): the segment updates within
 * ≤100 ms (optimistic), the status says "Applying 80%…", confirmation names
 * the value and time, and the toast names the value and consequence. If the EC
 * write fails, the segment **reverts** and an inline error offers "Try again";
 * it never shows a toast that fails to say what changed.
 *
 * Merge f4/battery-poc × f4/tabs-cognitive: ownership of `care` moved to the
 * tab (so the hero can say "charges to 100%"), while this card continues to
 * name the hardware state (paused/on battery) and show a time-stamped
 * confirmation, as in the cognitive tab.
 */

import { useState } from 'react';
import { t } from '../hooks/useI18n';
import { useToast } from '../contexts/ToastContext';
import { getUserFriendlyMessage, parseErrorResponse, type TranslateFn } from '../types/error';
import type { ChargeHoldState, ChargeLimitState } from '../types/charge';
import InfoModal, { InfoRow, InfoSection } from './InfoModal';
import { Card } from './ui/card';
import { Icon } from './ui/icons';
import { IconButton } from './ui/icon-button';
import { Segmented, type SegmentedOption } from './ui/segmented';
import { Switch } from './ui/switch';

// `useI18n` types keys as a literal union, while `error.ts`'s TranslateFn
// accepts any string; wrap it to match the codebase pattern.
const translate: TranslateFn = (key) => t(key as never);

const LEVELS = [40, 50, 60, 70, 80, 90, 100] as const;
const RECOMMENDED = 80;

/** Local wall-clock HH:MM; confirmation says *when*, not just *what*. */
function clockTime(): string {
  const d = new Date();
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

export interface ChargingProtectionProps {
  /** Configured limit; 100 = no limit. */
  threshold: number;
  /** Current battery level; fallback for `battery.level` (compat). */
  level?: number;
  /** null = `get_battery_care` is still loading. */
  care?: boolean | null;
  carePending?: boolean;
  /** Writes the threshold (parent handles optimistic update and revert). */
  onThresholdChange: (threshold: number) => Promise<void>;
  /** Enables protection **and** applies the limit in one gesture. */
  onEnableCare?: (limit: number) => Promise<void>;
  /** Disables protection (the limit becomes 100). */
  onDisableCare?: () => Promise<void>;
  /**
   * Battery snapshot. Compatible with older callers; when present, it lets us
   * name the "on battery" state that `level` alone cannot provide.
   */
  battery?: { level: number; is_charging: boolean; is_plugged: boolean } | null;
  /**
   * Firmware state for the limit (`get_charge_limit_state`).
   *
   * `null`/`undefined` = not read yet. Without this state, the card **does not**
   * claim charging is paused: the previous version inferred "paused" from
   * `level > limit`, turning a limit that never reached the EC
   * (94% with an 80% limit) into a false message.
   */
  limitState?: ChargeLimitState | null;
  /**
   * Actual charge-control phase (`get_charge_hold_state`).
   *
   * Provided by the backend, based on the latest firmware read-back and
   * battery snapshot. When present, it controls the status line: "holding at
   * 80%", "above the limit; this firmware does not discharge", or "charging
   * to 80%".
   */
  holdState?: ChargeHoldState | null;
}

export default function ChargingProtection({
  threshold,
  level,
  care = null,
  carePending = false,
  onThresholdChange,
  onEnableCare,
  onDisableCare,
  battery = null,
  limitState = null,
  holdState = null,
}: ChargingProtectionProps) {
  const [optimistic, setOptimistic] = useState<number | null>(null);
  const [applying, setApplying] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [showInfo, setShowInfo] = useState(false);
  /** Last applied change, with its value and application time. */
  const [confirmation, setConfirmation] = useState<string | null>(null);
  const { addToast } = useToast();

  const careEnabled = care === true;
  const display = optimistic ?? (careEnabled ? threshold : 100);
  const busy = applying || carePending;
  const currentLevel = level ?? battery?.level ?? 0;
  const plugged = battery?.is_plugged ?? true;

  // Without `onEnableCare`/`onDisableCare`, delegate to `onThresholdChange`
  // (the parent writes to the EC and stores `care`).
  const enableCare = onEnableCare ?? onThresholdChange;
  const disableCare = onDisableCare ?? (() => onThresholdChange(100));

  const options: SegmentedOption[] = LEVELS.map((value) => ({
    value,
    label: `${value}%`,
    badge: value === RECOMMENDED ? t('charging.recommended') : undefined,
  }));

  /** One gesture: update immediately, write, then revert on failure. */
  const apply = async (value: number) => {
    if (busy || care === null) return;
    setOptimistic(value);
    setApplying(true);
    setFailure(null);
    try {
      if (!careEnabled) {
        await enableCare(value);
        setConfirmation(t('charging.appliedCareOn', { time: clockTime(), limit: value }));
        addToast({
          message: t('battery.toast.careAndLimit', { limit: value }),
          type: 'success',
        });
      } else {
        await onThresholdChange(value);
        setConfirmation(t('charging.appliedLimit', { level: value, time: clockTime() }));
        addToast({
          message: t('battery.toast.limitApplied', { limit: value }),
          type: 'success',
        });
      }
    } catch (e) {
      setOptimistic(null);
      setConfirmation(null);
      setFailure(getUserFriendlyMessage(parseErrorResponse(e), translate));
    } finally {
      setApplying(false);
      setOptimistic(null);
    }
  };

  const toggleCare = async (next: boolean) => {
    if (busy || care === null) return;
    setFailure(null);
    try {
      if (next) {
        const limit = display < 100 ? display : RECOMMENDED;
        await enableCare(limit);
        setConfirmation(t('charging.appliedCareOn', { time: clockTime(), limit }));
        addToast({
          message: t('battery.toast.careAndLimit', { limit }),
          type: 'success',
        });
      } else {
        await disableCare();
        setConfirmation(t('charging.appliedCareOff', { time: clockTime() }));
        addToast({ message: t('battery.toast.careOff'), type: 'info' });
      }
    } catch (e) {
      setFailure(getUserFriendlyMessage(parseErrorResponse(e), translate));
    }
  };

  // Actual firmware state. `applied` is true only when the WMAA read-back
  // matches the registry request; otherwise there is no proof the EC received
  // the limit, and the card must not say "paused".
  const applied = limitState ? limitState.applied : null;
  const hardwareKnown = limitState?.hardware_threshold != null;
  const paused = careEnabled && display < 100 && currentLevel > display && applied === true;
  // Requested limit ≠ hardware state: firmware disagreed or did not respond.
  const notApplied = careEnabled && display < 100 && applied === false;
  // Age of the last verified state (cached confirmations may be minutes old).
  const verifiedAgeMin = (() => {
    const at = limitState?.last_verified_ms;
    if (limitState?.source !== 'cache' || at == null) return null;
    return Math.max(0, Math.round((Date.now() - at) / 60000));
  })();

  const derived = (() => {
    if (failure) return null;
    if (applying)
      return { text: t('battery.applying', { limit: display }), tone: 'muted' as const };
    if (care === null) return { text: t('common.loading'), tone: 'muted' as const };
    if (!careEnabled) return { text: t('battery.phase.careOff'), tone: 'muted' as const };
    if (display >= 100) return { text: t('battery.phase.noLimit'), tone: 'muted' as const };
    if (currentLevel > display)
      return applied === false
        ? { text: t('battery.limitNotApplied'), tone: 'warn' as const }
        : { text: t('battery.limitAboveLevel'), tone: 'warn' as const };
    return { text: t('battery.limitDerived', { limit: display }), tone: 'neutral' as const };
  })();

  const stateText =
    care === null || failure || applying || !careEnabled || display >= 100
      ? null
      : !plugged
        ? t('charging.state.unplugged')
        : paused
          ? t('charging.state.paused', { level: currentLevel, limit: display })
          : null;

  // Prefer the backend phase when available: it knows whether the limit is
  // active in firmware and whether the pack is above it. Otherwise, use the
  // legacy inference, which never claims "paused" without `applied`.
  const hold =
    holdState && careEnabled && display < 100 && !applying && !failure ? holdState : null;
  const holdText = (() => {
    if (!hold) return null;
    const levelNow = hold.level ?? currentLevel;
    switch (hold.phase) {
      case 'holding':
        return t('charging.hold.holding', { level: levelNow, limit: hold.limit });
      case 'above_limit':
        return t('charging.hold.aboveLimit', { level: levelNow, limit: hold.limit });
      case 'charging':
        return t('charging.hold.charging', { limit: hold.limit });
      case 'idle':
        return t('charging.hold.idle', { limit: hold.limit });
      case 'on_battery':
        return t('charging.hold.onBattery', { limit: hold.limit });
      case 'drifted':
        return t('charging.hold.drifted', { limit: hold.limit });
      case 'unknown':
        return t('charging.hold.unknown');
      default:
        return null;
    }
  })();
  const statusText = holdText ?? stateText;

  return (
    <Card
      title={t('battery.careTitle')}
      action={
        <IconButton
          icon="info"
          label={t('charging.infoModal.title')}
          onClick={() => setShowInfo(true)}
        />
      }
    >
      <Switch
        label={t('battery.careSwitch')}
        desc={t('battery.careDesc', { limit: display < 100 ? display : RECOMMENDED })}
        hint={t('hint.chargeCare')}
        hintLabel={t('hint.about', { name: t('battery.careSwitch') })}
        checked={careEnabled}
        pending={carePending}
        disabled={care === null}
        disabledReason={care === null ? t('common.loading') : undefined}
        onChange={(next) => void toggleCare(next)}
      />

      <div className="mc-seg-wrap">
        <Segmented
          label={t('battery.limitLabel')}
          hint={t('hint.chargeLimit')}
          hintLabel={t('hint.about', { name: t('battery.limitLabel') })}
          options={options}
          value={display}
          pending={applying}
          onChange={(value) => void apply(value)}
          disabledReason={
            care === null
              ? t('common.loading')
              : !careEnabled
                ? t('battery.enableToChoose')
                : undefined
          }
          onDisabledSelect={(value) => void apply(value)}
          onDisabledClick={() => void apply(RECOMMENDED)}
        />
      </div>

      {statusText && (
        <div
          className="charge-state"
          role="status"
          aria-live="polite"
          data-testid="charge-hold"
          data-phase={hold?.phase ?? 'derived'}
        >
          {statusText}
        </div>
      )}

      {notApplied && (
        <div className="mc-note mc-note--warning" role="status" data-testid="limit-not-applied">
          <Icon name="info" size={16} />
          <span>
            {hardwareKnown
              ? t('charging.state.notApplied', {
                  hardware: limitState?.hardware_threshold ?? 100,
                  limit: display,
                })
              : verifiedAgeMin != null
                ? t('charging.state.unconfirmedCached', { minutes: verifiedAgeMin })
                : t('charging.state.unconfirmed')}
          </span>
        </div>
      )}

      {paused && plugged && (
        <details className="charge-why">
          <summary>{t('common.why')}</summary>
          <p>{t('charging.state.why', { level: currentLevel, limit: display })}</p>
        </details>
      )}

      {failure ? (
        <div className="mc-note mc-note--danger" role="alert">
          <Icon name="info" size={16} />
          <span>
            {t('battery.applyFailed')} {failure}
          </span>
          <span className="mc-note__spacer" />
          <button type="button" className="mc-linkbtn" onClick={() => void apply(display)}>
            {t('battery.retry')}
          </button>
        </div>
      ) : (
        derived &&
        !holdText && (
          <div
            className={`mc-hero__phase${
              derived.tone === 'warn'
                ? ' mc-hero__phase--warn'
                : derived.tone === 'muted'
                  ? ' mc-hero__phase--muted'
                  : ''
            }`}
            data-testid="limit-derived"
          >
            {derived.text}
          </div>
        )
      )}

      {/* Confirmation of the last action: value, time, and effect. */}
      {confirmation && !failure && (
        <div className="charge-confirm" role="status" aria-live="polite">
          <span className="charge-confirm-icon" aria-hidden="true">
            <Icon name="check" size={16} />
          </span>
          <span>{confirmation}</span>
        </div>
      )}

      {/* Engineering details, one disclosure away. */}
      <details className="charge-why">
        <summary>{t('common.technicalTerm')}</summary>
        <p>{t('charging.technicalTerm')}</p>
      </details>

      <InfoModal
        open={showInfo}
        onClose={() => setShowInfo(false)}
        title={t('charging.infoModal.title')}
      >
        <InfoRow label={t('charging.infoModal.functionLabel')}>
          {t('charging.infoModal.functionDesc')}
        </InfoRow>
        <InfoRow label={t('charging.infoModal.requiresLabel')}>
          {t('charging.infoModal.requiresDesc')}
        </InfoRow>
        <InfoRow label={t('charging.infoModal.behaviorLabel')}>
          {t('charging.infoModal.behaviorDesc')}
        </InfoRow>
        <InfoSection>
          <div className="mc-note mc-note--warning">
            <strong>{t('charging.infoModal.warningLabel')}</strong>{' '}
            {t('charging.infoModal.warningDesc')}
          </div>
        </InfoSection>
      </InfoModal>
    </Card>
  );
}
