/**
 * Live usage: the first Overview section.
 *
 * Four tiles: CPU %, GPU %, used/total RAM, and battery (level + status),
 * with CPU/GPU temperature as a processor-tile subline.
 *
 * Data comes from the existing sampler: `get_system_info` (PDH, the 2 s fast
 * leg of `useHardware`), `get_fan_info` (ESIF, 2 s), and `get_battery_info`
 * (15 s slow leg). This section does not start a second backend sampler:
 * concurrent `get_fan_info` reads can stack abandoned calls (STAB-ROUND-1:
 * 2,221 calls in 74 min). It only refreshes the system leg, using the hook's
 * existing `fastPollSystem` via `refreshSystem`, scheduled with chained
 * `setTimeout` calls through `runBounded` (`lib/boundedPoll.ts`), never a loose
 * `setInterval`. The hook's in-flight guard coalesces extra triggers.
 *
 * Missing values display as `,` (`./format.ts`). Charge current is unavailable
 * in the backend's `SystemInfo`, and no sparkline primitive exists in the app.
 */

import { memo, useEffect } from 'react';
import { runBounded } from '../../lib/boundedPoll';
import { t } from '../../hooks/useI18n';
import type { BatteryInfo, FanInfo, SystemInfo } from '../../types/hardware';
import { Card } from '../ui/card';
import { Icon } from '../ui/icons';
import { EMPTY, fmtNumber } from './format';

/** Same cadence as the hook's fast leg (1-2 s). */
const REFRESH_MS = 2000;

interface Props {
  systemInfo: SystemInfo | null;
  fan: FanInfo | null;
  battery: BatteryInfo | null;
  loading?: boolean;
  /**
   * The `useHardware` system leg (`fastPollSystem`). Optional for tests and
   * consumers without the hook; without it, this section does not refresh.
   */
  refreshSystem?: () => Promise<void>;
}

function batteryStateLabel(battery: BatteryInfo | null): string | null {
  if (!battery) return null;
  if (battery.is_charging) return t('overview.live.charging');
  if (battery.is_plugged) return t('overview.live.ac');
  return t('overview.live.discharging');
}

function OverviewLiveBase({ systemInfo, fan, battery, loading, refreshSystem }: Props) {
  // Chain refreshes: leg to next tick. No interval or timer surviving unmount.
  useEffect(() => {
    if (typeof refreshSystem !== 'function') return;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const schedule = () => {
      if (cancelled) return;
      timer = setTimeout(tick, REFRESH_MS);
    };
    const tick = () => {
      // Match the hook's behavior when the window is hidden (tray).
      if (typeof document !== 'undefined' && document.visibilityState !== 'visible') {
        schedule();
        return;
      }
      void runBounded([() => Promise.resolve(refreshSystem())], { limit: 1 }).finally(schedule);
    };
    tick();
    return () => {
      cancelled = true;
      if (timer !== undefined) clearTimeout(timer);
    };
  }, [refreshSystem]);

  const cpuUsage = systemInfo ? systemInfo.cpu_usage : null;
  const gpuUsage = systemInfo ? systemInfo.gpu_usage : null;
  const cpuTemp = fan ? fan.cpu_temp_celsius : null;
  const gpuTemp = fan ? fan.gpu_temp_celsius : null;
  const ramValue = systemInfo
    ? `${fmtNumber(systemInfo.ram_used_gb, 1)} / ${fmtNumber(systemInfo.ram_total_gb, 0)}`
    : EMPTY;
  const batteryLevel = battery ? battery.level : null;
  const batteryState = batteryStateLabel(battery);

  return (
    <Card
      title={t('overview.live.title')}
      icon={<Icon name="bolt" size={16} />}
      loading={loading}
      aria-label={t('overview.live.title')}
    >
      <div className="grid-4" data-testid="live-usage">
        <div className="mc-tile" data-testid="live-cpu">
          <span className="mc-tile__label">{t('overview.live.cpu')}</span>
          <span className="mc-tile__value">
            {fmtNumber(cpuUsage, 0)}
            {cpuUsage != null && <span className="mc-tile__unit">%</span>}
          </span>
          <span className="mc-tile__sub">
            {cpuTemp != null ? fmtNumber(cpuTemp, 1) : EMPTY}
            {cpuTemp != null && <span className="mc-tile__unit">°C</span>}
          </span>
        </div>

        <div className="mc-tile" data-testid="live-gpu">
          <span className="mc-tile__label">{t('overview.live.gpu')}</span>
          <span className="mc-tile__value">
            {fmtNumber(gpuUsage, 0)}
            {gpuUsage != null && <span className="mc-tile__unit">%</span>}
          </span>
          <span className="mc-tile__sub">
            {gpuTemp != null ? fmtNumber(gpuTemp, 1) : EMPTY}
            {gpuTemp != null && <span className="mc-tile__unit">°C</span>}
          </span>
        </div>

        <div className="mc-tile" data-testid="live-ram">
          <span className="mc-tile__label">{t('overview.live.ram')}</span>
          <span className="mc-tile__value mc-tile__value--wide">
            {ramValue}
            {systemInfo && <span className="mc-tile__unit">GB</span>}
          </span>
        </div>

        <div className="mc-tile" data-testid="live-battery">
          <span className="mc-tile__label">{t('overview.live.battery')}</span>
          <span className="mc-tile__value">
            {fmtNumber(batteryLevel, 0)}
            {batteryLevel != null && <span className="mc-tile__unit">%</span>}
          </span>
          <span className="mc-tile__sub">{batteryState ?? EMPTY}</span>
        </div>
      </div>
    </Card>
  );
}

export const OverviewLive = memo(OverviewLiveBase);
export default OverviewLive;
