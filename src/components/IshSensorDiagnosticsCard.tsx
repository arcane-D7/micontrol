import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { t } from '../hooks/useI18n';

type Sensor = {
  name: string;
  status: 'available' | 'unavailable' | 'unknown' | 'stale';
  reason: string | null;
  value: Record<string, number | null> | null;
  timestamp: number | null;
  source: string;
};
type Snapshot = { consent: boolean; sensors: Sensor[] };

export default function IshSensorDiagnosticsCard() {
  const [snapshot, setSnapshot] = useState<Snapshot>({ consent: false, sensors: [] });
  const [busy, setBusy] = useState(false);

  const refresh = async () => {
    try {
      setSnapshot(await invoke<Snapshot>('get_ish_sensor_diagnostics'));
    } catch {
      setSnapshot({ consent: false, sensors: [] });
    }
  };

  useEffect(() => {
    void refresh();
  }, []);
  useEffect(() => {
    if (!snapshot.consent) return;
    const timer = window.setInterval(() => {
      void refresh();
    }, 3000);
    return () => window.clearInterval(timer);
  }, [snapshot.consent]);

  const changeConsent = async (enabled: boolean) => {
    setBusy(true);
    try {
      setSnapshot(await invoke<Snapshot>('set_ish_sensor_consent', { enabled }));
    } catch {
      await refresh();
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="card" aria-labelledby="ish-sensors-title">
      <h2 className="card-title" id="ish-sensors-title">
        {t('ish.title')}
      </h2>
      <p className="page-subtitle">{t('ish.description')}</p>
      <p>{t('ish.privacy')}</p>
      <label>
        <input
          type="checkbox"
          checked={snapshot.consent}
          disabled={busy}
          onChange={(event) => void changeConsent(event.target.checked)}
        />
        {t('ish.consent')}
      </label>
      {snapshot.consent && (
        <ul>
          {snapshot.sensors.map((sensor) => (
            <li key={sensor.name}>
              <strong>{t(`ish.sensor.${sensor.name}` as 'ish.title')}</strong>:{' '}
              {t(`ish.status.${sensor.status}` as 'ish.title')}
              {sensor.value && <code> {JSON.stringify(sensor.value)}</code>}
              {sensor.timestamp !== null && (
                <small> · {new Date(sensor.timestamp).toLocaleString()}</small>
              )}
              {sensor.reason && <small> · {sensor.reason}</small>}
              <small> · {sensor.source}</small>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
