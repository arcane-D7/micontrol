import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { t } from '../hooks/useI18n';
import type { EcSensorData } from '../types/hardware';

export default function MiutDiagnosticCard() {
  const [value, setValue] = useState<number | null>(null);

  useEffect(() => {
    void invoke<EcSensorData>('wmi_ec_read_sensor_data')
      .then((data) => setValue(data.mi_usage_type))
      .catch(() => setValue(null));
  }, []);

  return (
    <section className="card" aria-labelledby="miut-title">
      <h2 className="card-title" id="miut-title">
        {t('iot.device.miutTitle')}
      </h2>
      <p className="page-subtitle">{t('iot.device.miutDescription')}</p>
      <div className="stat-row">
        <span className="stat-label">{t('iot.device.miutValue')}</span>
        <span className="stat-value">
          {value === null ? t('iot.device.miutUnavailable') : value}
        </span>
      </div>
    </section>
  );
}
