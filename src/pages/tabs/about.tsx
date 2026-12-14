import { useEffect, useState } from 'react';
import { PageHeader } from './PageHeader';
import { invoke } from '@tauri-apps/api/core';
import { t } from '../../hooks/useI18n';
import AppUpdateBanner from '../../components/AppUpdateBanner';
import AutoUpdateCard from '../../components/AutoUpdateCard';
import type { AppUpdateState, AppUpdateInfo } from '../../hooks/useAutoUpdate';
import { Icon } from '../../components/ui/icons';

const APP_VERSION = typeof __APP_VERSION__ !== 'undefined' ? __APP_VERSION__ : 'unknown';

interface BuildMetadata {
  version: string;
  commit: string;
  build_time: string;
  profile: string;
  hash: string;
}

const UNKNOWN_METADATA: BuildMetadata = {
  version: APP_VERSION,
  commit: 'unknown',
  build_time: 'unknown',
  profile: 'unknown',
  hash: 'unknown',
};

interface Props {
  appUpdateState?: AppUpdateState;
  appUpdateInfo?: AppUpdateInfo | null;
  appUpdateProgress?: number;
  appUpdateError?: string;
  onCheckAppUpdate?: () => void;
  onInstallAppUpdate?: () => void;
  onDismissAppUpdate?: () => void;
}

export default function AboutTab({
  appUpdateState = 'idle',
  appUpdateInfo = null,
  appUpdateProgress = 0,
  appUpdateError = '',
  onCheckAppUpdate,
  onInstallAppUpdate,
  onDismissAppUpdate,
}: Props) {
  const [buildMetadata, setBuildMetadata] = useState<BuildMetadata>(UNKNOWN_METADATA);

  useEffect(() => {
    void invoke<BuildMetadata>('get_build_metadata')
      .then((metadata) => setBuildMetadata({ ...UNKNOWN_METADATA, ...metadata }))
      .catch(() => setBuildMetadata(UNKNOWN_METADATA));
  }, []);

  const formattedBuildTime =
    buildMetadata.build_time !== 'unknown' && !Number.isNaN(Date.parse(buildMetadata.build_time))
      ? `${buildMetadata.build_time.slice(0, 16).replace('T', ' ')} UTC`
      : 'unknown';

  return (
    <>
      <PageHeader title={t('about.title')} />

      {/* App self-update banner */}
      {onCheckAppUpdate && onInstallAppUpdate && onDismissAppUpdate && (
        <AppUpdateBanner
          state={appUpdateState}
          updateInfo={appUpdateInfo}
          progress={appUpdateProgress}
          errorMsg={appUpdateError}
          onCheck={onCheckAppUpdate}
          onInstall={onInstallAppUpdate}
          onDismiss={onDismissAppUpdate}
        />
      )}

      <div className="card">
        <div className="grid-2">
          <div>
            <div className="stat-row">
              <span className="stat-label">{t('about.appName')}</span>
              <span className="stat-value">MiControl</span>
            </div>
            <div className="stat-row">
              <span className="stat-label">{t('about.version')}</span>
              <span className="stat-value">{buildMetadata.version}</span>
            </div>
            <div className="stat-row">
              <span className="stat-label">{t('about.commit')}</span>
              <span className="stat-value" style={{ fontFamily: 'monospace' }}>
                {buildMetadata.commit === 'unknown' ? t('about.unknown') : buildMetadata.commit}
              </span>
            </div>
            <div className="stat-row">
              <span className="stat-label">{t('about.buildTime')}</span>
              <span className="stat-value">
                {formattedBuildTime === 'unknown' ? t('about.unknown') : formattedBuildTime}
              </span>
            </div>
            <div className="stat-row">
              <span className="stat-label">{t('about.buildHash')}</span>
              <span className="stat-value" style={{ fontFamily: 'monospace' }}>
                {buildMetadata.hash === 'unknown'
                  ? t('about.unknown')
                  : buildMetadata.hash.slice(0, 16)}
              </span>
            </div>
            <div className="stat-row">
              <span className="stat-label">{t('about.device')}</span>
              <span className="stat-value">Xiaomi Laptop Pro</span>
            </div>
          </div>
          <div>
            <div className="stat-row">
              <span className="stat-label">{t('about.author')}</span>
              <span className="stat-value">{t('about.contributors')}</span>
            </div>
            <div className="stat-row">
              <span className="stat-label">{t('about.license')}</span>
              <span className="stat-value">{t('about.license')}</span>
            </div>
            <div className="stat-row">
              <span className="stat-label">{t('about.github')}</span>
              <span className="stat-value">{t('about.githubRepo')}</span>
            </div>
          </div>
        </div>
        <p style={{ marginTop: 16, fontSize: 12, color: 'var(--color-text-muted)' }}>
          {t('about.description')}
        </p>
      </div>
      <div className="card">
        <h2 className="card-title">{t('about.drivers')}</h2>
        <div className="grid-2">
          <div className="stat-row">
            <span className="stat-label">{t('about.driversList.virtualControlHID')}</span>
          </div>
          <div className="stat-row">
            <span className="stat-label">{t('about.driversList.iotDriver')}</span>
          </div>
        </div>
      </div>

      {/* S45-001: silent self-update via the privileged bridge service.
          REMOVED from the UI (S50): the path-input card let any user point
          the SYSTEM bridge at an arbitrary .exe , a privilege-escalation
          vector. The backend now only accepts genuine MiControl installers
          (name + Authenticode), and the card is dev-only (hidden from users).
          Auto-update (S45-002) remains, driven by a trusted feed URL. */}

      {/* S49: Buy me a coffee , optional thank-you donation */}
      <div className="card">
        <h2 className="card-title">{t('about.support.title')}</h2>
        <div style={{ display: 'flex', alignItems: 'flex-start', gap: 14 }}>
          <span
            aria-hidden="true"
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              justifyContent: 'center',
              width: 44,
              height: 44,
              borderRadius: 12,
              background: 'color-mix(in oklab, var(--warning) 15%, transparent)',
              color: 'var(--warning)',
              flexShrink: 0,
            }}
          >
            <Icon name="coffee" size={22} />
          </span>
          <div style={{ flex: 1, minWidth: 0 }}>
            <p
              className="text-sm"
              style={{ color: 'var(--color-text-muted)', marginBottom: 12, lineHeight: 1.6 }}
            >
              {t('about.support.desc')}
            </p>
            <div style={{ display: 'flex', gap: 10, flexWrap: 'wrap' }}>
              <button
                type="button"
                className="btn-primary btn-sm"
                onClick={() =>
                  void invoke('open_external_url', {
                    url: 'https://buymeacoffee.com/freitasma1t',
                  }).catch((e) => console.error('[support] open failed:', e))
                }
              >
                <Icon name="coffee" size={16} /> {t('about.support.bmc')}
              </button>
              <button
                type="button"
                className="btn-ghost btn-sm"
                onClick={() =>
                  void invoke('open_external_url', {
                    url: 'https://github.com/arcane-D7/micontrol',
                  }).catch((e) => console.error('[support] open failed:', e))
                }
              >
                <Icon name="star" size={16} /> {t('about.support.star')}
              </button>
            </div>
            <p
              className="text-xs"
              style={{
                color: 'var(--color-text-dim)',
                marginTop: 12,
                marginBottom: 0,
                lineHeight: 1.5,
              }}
            >
              {t('about.support.note')}
            </p>
          </div>
        </div>
      </div>

      {/* S45-002: auto-update toggle (off by default) + hidden dev beta feed */}
      <AutoUpdateCard />
    </>
  );
}
