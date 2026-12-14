import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { t } from '../hooks/useI18n';
import type { EcLogDiagnostics } from '../types/hardware';

export default function EcLogDiagnosticsCard() {
  const [diagnostics, setDiagnostics] = useState<EcLogDiagnostics | null>(null);

  useEffect(() => {
    let active = true;
    void invoke<EcLogDiagnostics>('get_ec_log_diagnostics').then(
      (value) => {
        if (active) setDiagnostics(value);
      },
      () => {
        if (active) {
          setDiagnostics({
            status: 'unavailable',
            source: 'get_ec_log_diagnostics',
            timestamp: null,
            reason: t('system.ecLog.readFailed'),
          });
        }
      },
    );
    return () => {
      active = false;
    };
  }, []);

  const status = diagnostics?.status ?? 'loading';
  return (
    <article className="mc-card" aria-label={t('system.ecLog.title')}>
      <h2 className="mc-card__title">{t('system.ecLog.title')}</h2>
      <div className="system-health-row">
        <div className="system-health-label">{t('system.ecLog.status')}</div>
        <div className="system-health-value">
          {status === 'loading' ? t('common.loading') : t(`system.ecLog.${status}`)}
        </div>
      </div>
      <div className="system-health-row">
        <div className="system-health-label">{t('system.ecLog.source')}</div>
        <div className="system-health-value">{diagnostics?.source ?? t('common.loading')}</div>
      </div>
      <div className="system-health-row">
        <div className="system-health-label">{t('system.ecLog.timestamp')}</div>
        <div className="system-health-value">
          {diagnostics?.timestamp == null ? t('system.ecLog.noTimestamp') : diagnostics.timestamp}
        </div>
      </div>
      {diagnostics?.reason && (
        <div className="system-health-row">
          <div className="system-health-label">{t('system.ecLog.reason')}</div>
          <div className="system-health-value">{diagnostics.reason}</div>
        </div>
      )}
    </article>
  );
}
