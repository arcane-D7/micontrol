import { invoke } from '@tauri-apps/api/core';
import { useState, useEffect, useRef } from 'react';
import { t, getLanguage } from '../hooks/useI18n';
import type { DisplayInfo, HardwareCapabilities, AiBrightnessConfig } from '../types/hardware';
import {
  BRIGHTNESS_PRESETS,
  getActivePreset,
  getDefaultPresetConfig,
} from '../lib/brightnessPresets';
import { useToast } from '../contexts/ToastContext';
import ToggleRow from './ToggleRow';
import { Icon } from './ui/icons';
import { InfoHint } from './ui/info-hint';
interface Props {
  display: DisplayInfo | null;
  capabilities?: HardwareCapabilities;
  onBrightnessChange: (level: number) => Promise<void>;
  onHdrChange: (enabled: boolean) => Promise<void>;
  onAiBrightnessChange: (enabled: boolean) => Promise<void>;
  onAiBrightnessConfigChange: (config: AiBrightnessConfig) => Promise<void>;
  onRefreshRateChange?: (hz: number) => Promise<void>;
  onAdaptiveRefreshRateChange?: (enabled: boolean) => Promise<void>;
}

/** DisplayInfo.ambient_sensor as serialized by hw::display (camelCase by
 * serde's rename_all; unknown future states fall back to "unknown"). */
export type AmbientSensorStateWire = 'available' | 'no_sensor' | 'frozen_report' | 'unknown';

export function parseAmbientSensorState(value: unknown): AmbientSensorStateWire {
  return value === 'available' || value === 'no_sensor' || value === 'frozen_report'
    ? value
    : 'unknown';
}

/** i18n date formatting: "21 Nov" (pt) / "Nov 21" (en) style, never numeric-
 * only (the owner reads brightness diagnostics by day). */
function formatSensorDate(ms: number): string {
  const locale = getLanguage() === 'pt' ? 'pt-PT' : getLanguage();
  return new Intl.DateTimeFormat(locale, { day: 'numeric', month: 'short' }).format(new Date(ms));
}

function ScreenOffCard() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const run = async () => {
    setBusy(true);
    setError('');
    try {
      await invoke('turn_off_display');
    } catch (reason) {
      const raw = String(reason);
      try {
        const parsed = JSON.parse(raw) as { message?: unknown };
        setError(typeof parsed.message === 'string' ? parsed.message : raw);
      } catch {
        setError(raw);
      }
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="card">
      <h2 className="card-title">{t('display.screenOffTitle')}</h2>
      <p style={{ color: 'var(--text-muted)', lineHeight: 1.5 }}>
        {t('display.screenOffExplanation')}
      </p>
      <button className="btn btn-secondary" onClick={() => void run()} disabled={busy}>
        <Icon name="monitor" size={16} />{' '}
        {busy ? t('display.screenOffWaiting') : t('tray.turnOffScreen')}
      </button>
      {error && (
        <p role="alert" style={{ color: 'var(--color-danger)' }}>
          {error}
        </p>
      )}
    </section>
  );
}

export default function DisplaySettings({
  display,
  capabilities,
  onBrightnessChange,
  onHdrChange,
  onAiBrightnessChange,
  onAiBrightnessConfigChange,
  onRefreshRateChange,
  onAdaptiveRefreshRateChange,
}: Props) {
  const { addToast } = useToast();
  const [brightness, setBrightness] = useState(display?.brightness ?? 80);
  const isDragging = useRef(false);

  const handleAsync = async (label: string, fn: () => Promise<void>) => {
    try {
      await fn();
    } catch (e) {
      addToast({ message: `${label}: ${String(e)}`, type: 'error', onRetry: fn });
    }
  };

  // Keep slider in sync with external changes (Fn keys, OS events).
  // We only update while the user is NOT actively dragging the slider.
  useEffect(() => {
    if (!isDragging.current && display?.brightness != null) {
      setBrightness(display.brightness);
    }
  }, [display?.brightness]);
  const [sensitivityOpen, setSensitivityOpen] = useState(false);
  const cfg = display?.ai_brightness_config;
  const [localCfg, setLocalCfg] = useState<AiBrightnessConfig | null>(null);
  const editCfg = localCfg ?? cfg;
  const isDirty = localCfg !== null;

  if (!display) {
    return (
      <div className="card">
        <h2 className="card-title">{t('display.title')}</h2>
        <div className="skeleton" style={{ height: 80 }} />
        <ScreenOffCard />
      </div>
    );
  }

  // HDR is a per-display property in Windows: the toggle is only honest when the
  // backend positively reports at least one advanced-color display (it refuses
  // the write otherwise). An empty path list means the topology could not be
  // read, which is *not* the same as "no display supports HDR".
  const hdrPaths = display.hdr_displays ?? [];
  const hdrSupported = display.hdr_supported === true;
  const hdrKnown = hdrPaths.length > 0;
  const hdrDesc = !hdrSupported
    ? hdrKnown
      ? t('display.hdrNotSupported')
      : t('display.hdrUnknown')
    : display.hdr_enabled
      ? t('display.hdrEnabled')
      : t('display.hdrDisabled');
  const hdrSummary = hdrPaths
    .filter((d) => d.supported)
    .map((d) => d.label || d.device)
    .join(' · ');

  return (
    <div className="card">
      <h2 className="card-title">{t('display.title')}</h2>
      <div className="slider-row" style={{ marginBottom: 20 }}>
        <span className="slider-label">{t('display.brightness')}</span>
        <input
          type="range"
          min={10}
          max={100}
          value={brightness}
          onChange={(e) => setBrightness(Number(e.target.value))}
          onMouseDown={() => {
            isDragging.current = true;
          }}
          onTouchStart={() => {
            isDragging.current = true;
          }}
          onMouseUp={() => {
            isDragging.current = false;
            void handleAsync('Brightness', () => onBrightnessChange(brightness));
          }}
          onTouchEnd={() => {
            isDragging.current = false;
            void handleAsync('Brightness', () => onBrightnessChange(brightness));
          }}
        />
        <span className="slider-value">{brightness}%</span>
      </div>
      {display.brightness_source === 'wmi-fallback' && capabilities?.has_igcl === true && (
        <div
          style={{
            fontSize: 12,
            color: 'var(--color-text-muted)',
            marginTop: -12,
            marginBottom: 16,
          }}
        >
          {t('display.brightnessSourceWmi')}
        </div>
      )}
      <ToggleRow
        label={t('display.hdr')}
        desc={hdrDesc}
        hint={hdrSupported ? t('hint.displayHdr') : undefined}
        hintLabel={t('hint.about', { name: t('display.hdr') })}
        checked={display.hdr_enabled}
        disabled={!hdrSupported}
        onChange={(v) => void handleAsync('HDR', () => onHdrChange(v))}
      />
      {hdrSupported && hdrPaths.length > 1 && (
        <div
          style={{
            fontSize: 11,
            color: 'var(--color-text-dim)',
            marginTop: -8,
            marginBottom: 12,
            lineHeight: 1.4,
          }}
        >
          {t('display.hdrPerDisplay', { list: hdrSummary })}
        </div>
      )}
      <ToggleRow
        label={t('display.aiAdaptiveBrightness')}
        desc={
          capabilities != null && !capabilities.has_igcl ? t('display.igclNotAvailable') : undefined
        }
        hint={
          capabilities == null || capabilities.has_igcl
            ? t('hint.displayAdaptiveBrightness')
            : undefined
        }
        hintLabel={t('hint.about', { name: t('display.aiAdaptiveBrightness') })}
        checked={display.ai_brightness}
        onChange={(v) => void handleAsync('Adaptive brightness', () => onAiBrightnessChange(v))}
      />
      {display.ai_brightness && editCfg && (
        <div style={{ marginTop: 2, marginBottom: 8 }}>
          <button
            className="link-btn"
            style={{ fontSize: 12, color: 'var(--color-text-dim)' }}
            onClick={() => setSensitivityOpen((o) => !o)}
          >
            {sensitivityOpen ? (
              <Icon name="chevron-up" size={12} />
            ) : (
              <Icon name="chevron-down" size={12} />
            )}{' '}
            {t('display.sensitivityConfigure')}
          </button>

          {sensitivityOpen && (
            <div
              style={{
                marginTop: 10,
                padding: '12px 14px',
                background: 'var(--color-surface-raised, rgba(255,255,255,0.04))',
                borderRadius: 8,
              }}
            >
              {/* Live ambient lux reading */}
              <div
                style={{
                  display: 'flex',
                  justifyContent: 'space-between',
                  alignItems: 'center',
                  marginBottom: 14,
                  padding: '6px 8px',
                  background: 'var(--color-surface-sunken, rgba(0,0,0,0.15))',
                  borderRadius: 6,
                }}
              >
                <span style={{ fontSize: 12, color: 'var(--color-text-dim)' }}>
                  <Icon name="sun" size={16} /> {t('display.luxSensor')}
                </span>
                <span style={{ fontSize: 12, fontWeight: 600 }}>
                  {display.ambient_lux != null
                    ? `${display.ambient_lux.toFixed(0)} lux`
                    : ambientSensorNote(display.ambient_sensor)}
                </span>
              </div>

              {/* Mode: curve vs smart */}
              <div style={{ marginBottom: 14 }}>
                <div className="tray-section-label" style={{ marginBottom: 6 }}>
                  {t('display.modeLabel')}
                </div>
                <div style={{ display: 'flex', gap: 6 }}>
                  <button
                    className={`chip-btn${editCfg.mode === 'curve' ? ' active' : ''}`}
                    onClick={() => setLocalCfg({ ...editCfg, mode: 'curve' })}
                  >
                    <Icon name="chart-line" size={16} /> {t('display.modeCurve')}
                  </button>
                  <button
                    className={`chip-btn${editCfg.mode === 'smart' ? ' active' : ''}`}
                    onClick={() => setLocalCfg({ ...editCfg, mode: 'smart' })}
                  >
                    <Icon name="brain" size={16} /> {t('display.modeSmart')}
                  </button>
                </div>
                <div
                  style={{
                    fontSize: 11,
                    color: 'var(--color-text-dim)',
                    marginTop: 6,
                    lineHeight: 1.5,
                  }}
                >
                  {editCfg.mode === 'smart'
                    ? t('display.modeSmartDesc')
                    : t('display.modeCurveDesc')}
                </div>
                {editCfg.mode === 'smart' && <SmartModelInfo />}
              </div>

              {/* Preset chips */}
              <div style={{ marginBottom: 14 }}>
                <div className="tray-section-label" style={{ marginBottom: 6 }}>
                  {t('display.presets')}
                </div>
                <div style={{ display: 'flex', gap: 6 }}>
                  {BRIGHTNESS_PRESETS.map((p) => {
                    const isActive = getActivePreset(editCfg) === p.key;
                    return (
                      <button
                        key={p.key}
                        className={`chip-btn${isActive ? ' active' : ''}`}
                        title={t(p.hintKey)}
                        onClick={() => setLocalCfg({ ...editCfg, ...p.config, mode: editCfg.mode })}
                      >
                        <Icon name={p.icon} size={16} /> {t(p.labelKey)}
                      </button>
                    );
                  })}
                  {getActivePreset(editCfg) === null && (
                    <span
                      className="chip-btn active"
                      style={{ pointerEvents: 'none', opacity: 0.7 }}
                    >
                      <Icon name="pencil" size={16} /> {t('display.presetCustom')}
                    </span>
                  )}
                </div>
              </div>
              <div className="slider-row" style={{ marginBottom: 12 }}>
                <span className="slider-label" style={{ fontSize: 12 }}>
                  {t('display.sensitivityMin')}
                </span>
                <input
                  type="range"
                  min={5}
                  max={80}
                  step={5}
                  value={editCfg.min_brightness}
                  onChange={(e) =>
                    setLocalCfg({ ...editCfg, min_brightness: Number(e.target.value) })
                  }
                />
                <span className="slider-value" style={{ fontSize: 12 }}>
                  {editCfg.min_brightness}%
                </span>
              </div>

              {/* Max brightness */}
              <div className="slider-row" style={{ marginBottom: 12 }}>
                <span className="slider-label" style={{ fontSize: 12 }}>
                  {t('display.sensitivityMax')}
                </span>
                <input
                  type="range"
                  min={20}
                  max={100}
                  step={5}
                  value={editCfg.max_brightness}
                  onChange={(e) =>
                    setLocalCfg({ ...editCfg, max_brightness: Number(e.target.value) })
                  }
                />
                <span className="slider-value" style={{ fontSize: 12 }}>
                  {editCfg.max_brightness}%
                </span>
              </div>

              {/* Sensitivity */}
              <div className="slider-row" style={{ marginBottom: 4 }}>
                <span className="slider-label" style={{ fontSize: 12 }}>
                  {t('display.sensitivityLevel')}
                </span>
                <input
                  type="range"
                  min={10}
                  max={200}
                  step={10}
                  value={editCfg.sensitivity}
                  onChange={(e) => setLocalCfg({ ...editCfg, sensitivity: Number(e.target.value) })}
                />
                <span className="slider-value" style={{ fontSize: 12 }}>
                  {editCfg.sensitivity}
                </span>
              </div>
              <div
                style={{
                  display: 'flex',
                  justifyContent: 'space-between',
                  fontSize: 10,
                  color: 'var(--color-text-dim)',
                  marginBottom: 12,
                }}
              >
                <span>{t('display.sensitivitySubtle')}</span>
                <span>{t('display.sensitivityAggressive')}</span>
              </div>

              {/* Smoothing */}
              <div className="slider-row" style={{ marginBottom: 4 }}>
                <span className="slider-label" style={{ fontSize: 12 }}>
                  {t('display.sensitivitySmoothing')}
                </span>
                <input
                  type="range"
                  min={0}
                  max={90}
                  step={10}
                  value={editCfg.smoothing}
                  onChange={(e) => setLocalCfg({ ...editCfg, smoothing: Number(e.target.value) })}
                />
                <span className="slider-value" style={{ fontSize: 12 }}>
                  {editCfg.smoothing}
                </span>
              </div>
              <div
                style={{
                  display: 'flex',
                  justifyContent: 'space-between',
                  fontSize: 10,
                  color: 'var(--color-text-dim)',
                  marginBottom: 14,
                }}
              >
                <span>{t('display.sensitivityInstant')}</span>
                <span>{t('display.sensitivityGradual')}</span>
              </div>

              {/* How the settings work */}
              <div
                style={{
                  fontSize: 11,
                  color: 'var(--color-text-dim)',
                  background: 'var(--color-surface-sunken, rgba(0,0,0,0.15))',
                  borderRadius: 6,
                  padding: '8px 10px',
                  marginBottom: 14,
                  lineHeight: 1.6,
                }}
              >
                <div style={{ fontWeight: 600, marginBottom: 4 }}>
                  <Icon name="info" size={16} /> {t('display.sensitivityHowItWorks')}
                </div>
                <div style={{ marginBottom: 2 }}>· {t('display.sensitivityHelpMin')}</div>
                <div style={{ marginBottom: 2 }}>
                  ·{' '}
                  {t('display.sensitivityHelpLevel', {
                    lux: String(Math.round(200000 / editCfg.sensitivity)),
                  })}
                </div>
                <div>· {t('display.sensitivityHelpSmoothing')}</div>
              </div>

              <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
                <button
                  className="btn-primary"
                  disabled={!isDirty}
                  onClick={() => {
                    if (!localCfg) return;
                    void onAiBrightnessConfigChange(localCfg).then(() => setLocalCfg(null));
                  }}
                >
                  {t('display.sensitivitySave')}
                </button>
                <button
                  className="btn-ghost btn-sm"
                  title={t('display.resetDefaultDesc')}
                  onClick={() => {
                    const defaults = getDefaultPresetConfig();
                    const newCfg: AiBrightnessConfig = {
                      enabled: display.ai_brightness,
                      ...defaults,
                    };
                    void onAiBrightnessConfigChange(newCfg).then(() => setLocalCfg(null));
                  }}
                >
                  <Icon name="rotate-ccw" size={16} /> {t('display.resetDefault')}
                </button>
              </div>
            </div>
          )}
        </div>
      )}
      {/* Refresh rate selector */}
      {display.available_refresh_rates && display.available_refresh_rates.length > 1 ? (
        <div className="stat-row" style={{ marginTop: 8, alignItems: 'center' }}>
          <span className="stat-label mc-label-with-hint">
            <span>{t('display.refreshRate')}</span>
            <InfoHint
              label={t('hint.displayRefreshRate')}
              buttonLabel={t('hint.about', { name: t('display.refreshRate') })}
              side="bottom"
            />
          </span>
          <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
            {display.available_refresh_rates.map((hz) => {
              const isActive = hz === display.refresh_rate_hz;
              const isMax = hz === Math.max(...display.available_refresh_rates);
              return (
                <button
                  key={hz}
                  className={`chip-btn${isActive ? ' active' : ''}`}
                  title={
                    isMax && hz >= 90
                      ? `${hz} Hz: Windows 11 Dynamic Refresh Rate activates automatically at max Hz (switches 60\u2194${hz} Hz based on content)`
                      : `${hz} Hz`
                  }
                  onClick={() => {
                    if (!isActive)
                      void handleAsync(
                        'Refresh rate',
                        () => onRefreshRateChange?.(hz) ?? Promise.resolve(),
                      );
                  }}
                  style={{ minWidth: 52 }}
                >
                  {hz} Hz
                  {isMax && display.dynamic_refresh_rate_capable && <Icon name="star" size={12} />}
                </button>
              );
            })}
          </div>
        </div>
      ) : (
        <div className="stat-row" style={{ marginTop: 8 }}>
          <span className="stat-label">{t('display.refreshRate')}</span>
          <span className="stat-value">
            {display.refresh_rate_hz} {t('display.hz')}
          </span>
        </div>
      )}
      {display.dynamic_refresh_rate_capable && (
        <div
          style={{ fontSize: 11, color: 'var(--color-text-dim)', marginTop: 4, lineHeight: 1.4 }}
        >
          <Icon name="star" size={14} /> {t('display.drrActive')}
        </div>
      )}
      {/* Intel PSR2 DRRS toggle */}
      {onAdaptiveRefreshRateChange && (
        <ToggleRow
          label="Intel Adaptive Refresh Rate (PSR2 DRRS)"
          desc={
            display.adaptive_refresh_rate_pending_reboot
              ? t('display.psr2Pending', { hz: display.refresh_rate_hz })
              : display.adaptive_refresh_rate
                ? t('display.psr2Enabled', { hz: display.refresh_rate_hz })
                : t('display.psr2Disabled', { hz: display.refresh_rate_hz })
          }
          checked={display.adaptive_refresh_rate}
          onChange={(v) => {
            void (async () => {
              try {
                await onAdaptiveRefreshRateChange(v);
                addToast({
                  message: v ? t('display.psr2ToastOn') : t('display.psr2ToastOff'),
                  type: 'info',
                });
              } catch (e) {
                addToast({
                  message: t('display.psr2ToastError', { error: String(e) }),
                  type: 'error',
                });
              }
            })();
          }}
        />
      )}
      {onAdaptiveRefreshRateChange && (
        <div
          style={{
            fontSize: 11,
            color: 'var(--color-text-dim)',
            marginTop: 4,
            lineHeight: 1.5,
            paddingLeft: 2,
          }}
        >
          <Icon name="lightbulb" size={16} />{' '}
          {t('display.psr2Note', { hz: display.refresh_rate_hz })}
        </div>
      )}{' '}
      <ScreenOffCard />
    </div>
  );
}

// ── Ambient sensor note ──────────────────────────────────────────────────────

/** Text under the "Ambient light" row when there is no live lux reading,
 * driven by the backend diagnosis instead of a generic "unavailable": a
 * machine with no ALS says so; a machine whose sensor froze names the date
 * of the last real reading. */
function ambientSensorNote(sensor: DisplayInfo['ambient_sensor']): string {
  const state = parseAmbientSensorState(sensor?.state);
  if (state === 'no_sensor') {
    return t('display.sensorNoAmbient');
  }
  if (state === 'frozen_report') {
    const ms = sensor?.last_fresh_ms;
    return typeof ms === 'number' && ms > 0
      ? t('display.sensorFrozen', { date: formatSensorDate(ms) })
      : t('display.sensorFrozen', { date: t('display.luxNotAvailable') });
  }
  return t('display.luxNotAvailable');
}

// ── Smart model info panel ──────────────────────────────────────────────────

/** Fetches + displays the learned smart-brightness model stats and a
 *  "Reset learning" button. Shown only when Smart mode is selected. */
function SmartModelInfo() {
  const { addToast } = useToast();
  const [stats, setStats] = useState<{ total: number; buckets: number } | null>(null);
  const [resetting, setResetting] = useState(false);

  const load = async () => {
    try {
      const { invoke: invokeFn } = await import('@tauri-apps/api/core');
      const res = (await invokeFn('get_smart_brightness_model')) as {
        total_samples: number;
        mature_buckets: number;
      };
      setStats({ total: res.total_samples ?? 0, buckets: res.mature_buckets ?? 0 });
    } catch (e) {
      console.error('[display] get_smart_brightness_model failed:', e);
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const handleReset = async () => {
    setResetting(true);
    try {
      const { invoke: invokeFn } = await import('@tauri-apps/api/core');
      await invokeFn('reset_smart_brightness_model');
      setStats({ total: 0, buckets: 0 });
      addToast({ message: t('display.smartResetDone'), type: 'success' });
    } catch (e) {
      addToast({
        message: t('display.presetResetError', { error: String(e) }),
        type: 'error',
      });
    } finally {
      setResetting(false);
    }
  };

  return (
    <div
      style={{
        marginTop: 8,
        padding: '8px 10px',
        background: 'var(--color-surface-sunken, rgba(0,0,0,0.15))',
        borderRadius: 6,
        fontSize: 11,
        color: 'var(--color-text-dim)',
        lineHeight: 1.5,
      }}
    >
      <div style={{ fontWeight: 600, marginBottom: 4 }}>
        <Icon name="brain" size={16} /> {t('display.smartModelTitle')}
      </div>
      <div>
        {t('display.smartSamples', {
          count: stats?.total ?? 0,
          buckets: String(stats?.buckets ?? 0),
        })}
      </div>
      <button
        className="link-btn"
        style={{ fontSize: 11, color: 'var(--color-warning)', marginTop: 6, padding: 0 }}
        onClick={handleReset}
        disabled={resetting}
      >
        {resetting ? (
          '…'
        ) : (
          <>
            <Icon name="trash" size={16} /> {t('display.smartReset')}
          </>
        )}
      </button>
    </div>
  );
}
