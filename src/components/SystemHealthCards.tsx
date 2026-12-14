import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { t } from '../hooks/useI18n';
import type { BiosHardwareInfo, HardwareObservation, MeHealth } from '../types/hardware';
import { Icon } from './ui/icons';

function ObservationRow({
  label,
  item,
  loading = false,
  detail,
}: {
  label: string;
  item: HardwareObservation<string> | null;
  loading?: boolean;
  detail?: string;
}) {
  const value = loading ? t('common.loading') : (item?.value ?? t('system.systemHealth.unknown'));
  const status = loading
    ? 'loading'
    : item?.stale
      ? 'stale'
      : item?.value == null || item.value === ''
        ? 'unknown'
        : 'current';
  const statusText =
    status === 'loading'
      ? t('common.loading')
      : status === 'unknown'
        ? t('system.systemHealth.unknown')
        : status === 'stale'
          ? t('system.systemHealth.stale')
          : t('system.systemHealth.current');
  return (
    <div className="system-health-row">
      <div>
        <div className="system-health-label">{label}</div>
        <div className="system-health-value" title={detail}>
          {value}
        </div>
        <div className="system-health-meta">
          {item?.source ?? t('system.systemHealth.sourceUnknown')}
          {item?.timestamp
            ? ` · ${t('system.systemHealth.observedAt', { timestamp: item.timestamp })}`
            : ''}
        </div>
      </div>
      <span className={`system-health-status system-health-status-${status}`}>{statusText}</span>
    </div>
  );
}

export default function SystemHealthCards() {
  const [me, setMe] = useState<MeHealth | null>(null);
  const [bios, setBios] = useState<BiosHardwareInfo | null>(null);
  const [meLoading, setMeLoading] = useState(true);
  const [biosLoading, setBiosLoading] = useState(true);

  useEffect(() => {
    let active = true;
    void invoke<MeHealth>('get_me_health')
      .then((value) => {
        if (active) setMe(value);
      })
      .catch(() => {
        if (active) setMe(null);
      })
      .finally(() => {
        if (active) setMeLoading(false);
      });
    void invoke<BiosHardwareInfo>('get_bios_info')
      .then((value) => {
        if (active) setBios(value);
      })
      .catch(() => {
        if (active) setBios(null);
      })
      .finally(() => {
        if (active) setBiosLoading(false);
      });
    return () => {
      active = false;
    };
  }, []);

  return (
    <section
      className="mc-hairline system-health-grid"
      aria-label={t('system.systemHealth.sectionTitle')}
    >
      <article className="mc-card system-health-card">
        <h2 className="mc-card__title">
          <Icon name="info" size={16} /> {t('system.systemHealth.meTitle')}
        </h2>
        <p className="page-subtitle">{t('system.systemHealth.meDescription')}</p>
        <ObservationRow
          label={t('system.systemHealth.fwVersion')}
          item={me?.fw_version ?? null}
          loading={meLoading}
        />
        <ObservationRow
          label={t('system.systemHealth.healthState')}
          item={me?.health_state ?? null}
          loading={meLoading}
        />
        <ObservationRow
          label={t('system.systemHealth.manageabilityMode')}
          item={me?.manageability_mode ?? null}
          loading={meLoading}
        />
        <ObservationRow
          label={t('system.systemHealth.userSegmentType')}
          item={me?.user_segment_type ?? null}
          loading={meLoading}
        />
        {me?.services.map((service) => (
          <ObservationRow
            key={service.name}
            label={service.name}
            item={service.state}
            loading={meLoading}
          />
        ))}
        <ObservationRow
          label={t('system.systemHealth.events')}
          item={
            me
              ? {
                  value: me.events.value?.length
                    ? me.events.value
                        .slice(0, 5)
                        .map(
                          (event) =>
                            `${event.timestamp} ${event.level}: ${event.provider} ${event.id}: ${event.message}`,
                        )
                        .join(' | ')
                    : me.events.value === null
                      ? null
                      : t('system.systemHealth.noEvents'),
                  source: me.events.source,
                  timestamp: me.events.timestamp,
                  stale: me.events.stale,
                }
              : null
          }
          loading={meLoading}
        />
      </article>
      <article className="mc-card system-health-card">
        <h2 className="mc-card__title">
          <Icon name="gear" size={16} /> {t('system.systemHealth.biosTitle')}
        </h2>
        <p className="page-subtitle">{t('system.systemHealth.biosDescription')}</p>
        <ObservationRow
          label={t('system.systemHealth.biosVersion')}
          item={bios?.version ?? null}
          loading={biosLoading}
        />
        <ObservationRow
          label={t('system.systemHealth.biosDate')}
          item={bios?.release_date ?? null}
          loading={biosLoading}
        />
        <ObservationRow
          label={t('system.systemHealth.cpuid')}
          item={bios?.cpuid ?? null}
          loading={biosLoading}
        />
        <ObservationRow
          label={t('system.systemHealth.cpuidSignature')}
          item={bios?.cpuid_signature ?? null}
          loading={biosLoading}
        />
        <ObservationRow
          label={t('system.systemHealth.microcode')}
          item={bios?.microcode_revision ?? null}
          loading={biosLoading}
          detail={bios?.microcode_revision_raw.value ?? undefined}
        />
      </article>
    </section>
  );
}
