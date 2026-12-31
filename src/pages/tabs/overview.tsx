/**
 * Overview tab, "a summary of the whole app".
 *
 * Before: system card + battery card + performance selector. This omitted
 * everything identifying the machine (model, CPU, GPU, NPU, RAM, storage,
 * display) and the status known by the other 20 tabs.
 *
 * Now: five information blocks + shortcuts.
 * 1. Hardware     , identity, CPU, GPU, NPU (TOPS honestly shown as `,`)
 * 2. Temperature , CPU/GPU/SSD/ambient, with source shown
 * 3. Memory and storage, modules, speed, NVMe, space, health
 * 4. Battery      , level, phase, health, wear, cycles, adapter, voltage
 * 5. System status + Now, Windows/uptime/profile/OS Turbo, display/network/IoT
 * + "Go to...", each block opens the tab where it can be changed
 *
 * Data: `useHardware` (live, existing polling) + `useOverview` (static specs,
 * read once). Nothing here starts new heavy polling.
 *
 * `AiAdvisor` stays **outside** the `.mc-hairline` scope: it is a system card
 * antigo e herdar tokens hairline mudaria a sua cara.
 */

import { memo } from 'react';
import { PageHeader } from './PageHeader';
import { t } from '../../hooks/useI18n';
import { useBatteryCare } from '../../hooks/useBatteryCare';
import { useOverview } from '../../hooks/useOverview';
import { OverviewBattery } from '../../components/overview/OverviewBattery';
import {
  OverviewHardware,
  OverviewMemoryStorage,
} from '../../components/overview/OverviewHardware';
import { OverviewJump } from '../../components/overview/OverviewJump';
import { OverviewLive } from '../../components/overview/OverviewLive';
import { OverviewNow } from '../../components/overview/OverviewNow';
import { OverviewSystem } from '../../components/overview/OverviewSystem';
import { OverviewThermal } from '../../components/overview/OverviewThermal';
import { Icon } from '../../components/ui/icons';
import AiAdvisor from '../../components/AiAdvisor';

import type { Hardware, AiSettings } from './shared';

interface Props {
  hw: Hardware;
  ai: AiSettings;
  onOpenSettings: () => void;
  /** Change tabs ("Go to..." shortcuts). */
  onNavigate: (tab: string) => void;
}

function OverviewTab({ hw, ai, onOpenSettings, onNavigate }: Props) {
  const {
    snapshot,
    osTurbo,
    wifi,
    iot,
    services,
    loading: overviewLoading,
    refresh,
  } = useOverview();
  const { care } = useBatteryCare();

  const failed = !overviewLoading && snapshot == null;

  return (
    <>
      <PageHeader title={t('overview.title')} subtitle={t('overview.subtitle')} />

      <div className="mc-hairline mc-overview">
        {/* Consumo vivo , o primeiro bloco (CPU/GPU/RAM/temperaturas/bateria). */}
        <OverviewLive
          systemInfo={hw.systemInfo}
          fan={hw.fan}
          battery={hw.battery}
          loading={hw.loading}
          refreshSystem={hw.refreshSystem}
        />

        {failed && (
          <p className="mc-note mc-note--warning" role="status">
            <Icon name="alert-triangle" size={14} />
            {t('overview.specsFailed')}
            <span className="mc-note__spacer" />
            <button type="button" className="mc-linkbtn" onClick={() => void refresh()}>
              {t('overview.retry')}
            </button>
          </p>
        )}

        <div className="grid-2">
          <OverviewHardware snapshot={snapshot} loading={overviewLoading} />
          <div className="mc-stack">
            <OverviewThermal fan={hw.fan} loading={hw.loading} />
            <OverviewBattery
              battery={hw.battery}
              threshold={hw.chargingThreshold}
              care={care}
              loading={hw.loading}
            />
          </div>
        </div>

        <div className="grid-2">
          <OverviewMemoryStorage snapshot={snapshot} loading={overviewLoading} />
          <OverviewSystem
            snapshot={snapshot}
            perfMode={hw.performanceMode}
            osTurbo={osTurbo}
            services={services}
            loading={overviewLoading}
          />
        </div>

        <OverviewNow
          snapshot={snapshot}
          display={hw.display}
          wifi={wifi}
          iot={iot}
          loading={overviewLoading}
        />

        <OverviewJump onNavigate={onNavigate} />
      </div>

      <AiAdvisor hw={hw} ai={ai} onOpenSettings={onOpenSettings} />
    </>
  );
}

export default memo(OverviewTab);
