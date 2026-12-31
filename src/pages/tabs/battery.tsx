/**
 * Battery tab, hairline POC (spec §5.2/§5.3, 9 blocks).
 *
 * 1. Title + subtitle            → PageHeader
 * 2-5. Hero, bar + limit marker, charge phase, source/power/time
 *                                  → BatteryInfo
 * 6-8. Protection (switch), limit (segmented), derived line
 *                                  → ChargingProtection
 * 9. Detalhes (5 linhas)           → BatteryDetails
 *
 * This tab alone knows the limit **and** protection state, which lets it answer
 * the question the app cannot answer today: "why does it not reach
 * 100%?".
 */

import { memo, useCallback, useEffect, useRef, useState } from 'react';
import { PageHeader } from './PageHeader';
import { t } from '../../hooks/useI18n';
import BatteryInfoCard, { BatteryDetails } from '../../components/BatteryInfo';
import ChargingProtection from '../../components/ChargingProtection';
import { useBatteryCare } from '../../hooks/useBatteryCare';
import type { Hardware } from './shared';

interface Props {
  hw: Hardware;
}

/** Latest battery read received by this screen (state 2: "N seconds ago"). */
function useBatteryFreshness(hasBattery: boolean, ageMs?: number) {
  const lastReadRef = useRef<number | null>(null);
  const [updatedAgoSec, setUpdatedAgoSec] = useState<number | null>(null);
  const [lastReadClock, setLastReadClock] = useState<string | null>(null);

  // Reset on each new read (the slow poll runs every 15 s).
  useEffect(() => {
    if (!hasBattery) return;
    lastReadRef.current = Date.now() - (ageMs ?? 0);
    setUpdatedAgoSec(Math.round((ageMs ?? 0) / 1000));
    setLastReadClock(
      new Date(Date.now() - (ageMs ?? 0)).toLocaleTimeString(undefined, {
        hour: '2-digit',
        minute: '2-digit',
      }),
    );
  }, [hasBattery, ageMs]);

  // One tick per second for the counter only; data is not re-rendered.
  useEffect(() => {
    const id = setInterval(() => {
      if (lastReadRef.current == null) return;
      setUpdatedAgoSec(Math.round((Date.now() - lastReadRef.current) / 1000));
    }, 1000);
    return () => clearInterval(id);
  }, []);

  return { updatedAgoSec, lastReadClock };
}

function BatteryTab({ hw }: Props) {
  const {
    care,
    limitState,
    holdState,
    pending: carePending,
    setCare,
    reload: reloadCare,
  } = useBatteryCare();
  const { updatedAgoSec, lastReadClock } = useBatteryFreshness(
    hw.battery != null,
    hw.battery?.age_ms,
  );
  const { setChargingThreshold, refreshBattery } = hw;

  // State 3: battery-specific freshness state only.
  const staleSince = hw.battery != null && hw.battery.stale ? lastReadClock : null;
  // Empty: no read has succeeded and the initial load has failed.
  const unavailable = hw.battery == null && !hw.loading && hw.error != null;

  /** One gesture: enable protection and apply the limit; disable it if the limit fails. */
  const enableCare = useCallback(
    async (limit: number) => {
      await setCare(true);
      try {
        await setChargingThreshold(limit);
        await reloadCare();
      } catch (e) {
        await setCare(false).catch(() => {});
        throw e;
      }
    },
    [setCare, setChargingThreshold, reloadCare],
  );

  /** Turning protection off means "no limit" (100), as the EC does it. */
  const disableCare = useCallback(async () => {
    await setCare(false);
    await setChargingThreshold(100);
    await reloadCare();
  }, [setCare, setChargingThreshold, reloadCare]);

  /** Apply a level with protection enabled; reread the firmware state. */
  const applyThreshold = useCallback(
    async (limit: number) => {
      await setChargingThreshold(limit);
      await reloadCare();
    },
    [setChargingThreshold, reloadCare],
  );

  const retry = useCallback(() => {
    void refreshBattery();
  }, [refreshBattery]);

  return (
    <div className="mc-hairline">
      <PageHeader title={t('battery.title')} subtitle={t('battery.subtitle')} />

      <div className="mc-stack">
        <BatteryInfoCard
          battery={hw.battery}
          threshold={hw.chargingThreshold}
          care={care}
          limitApplied={limitState?.applied ?? null}
          updatedAgoSec={updatedAgoSec}
          staleSince={staleSince}
          unavailable={unavailable}
          onRetry={retry}
        />

        {hw.battery && (
          <ChargingProtection
            threshold={hw.chargingThreshold}
            level={hw.battery.level}
            care={care}
            carePending={carePending}
            onThresholdChange={applyThreshold}
            onEnableCare={enableCare}
            onDisableCare={disableCare}
            limitState={limitState}
            holdState={holdState}
          />
        )}

        {hw.battery && <BatteryDetails battery={hw.battery} />}
      </div>
    </div>
  );
}
export default memo(BatteryTab);
