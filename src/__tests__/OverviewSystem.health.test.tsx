import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import OverviewSystem from '../components/overview/OverviewSystem';
import { t } from '../hooks/useI18n';

const emptySnapshot = null;

describe('overview service health', () => {
  it('names each degraded service and reports its backend reason', () => {
    render(
      <OverviewSystem
        snapshot={emptySnapshot}
        perfMode="balance"
        osTurbo={null}
        services={{
          bridge: { state: 'healthy' },
          iot: { state: 'degraded', reason: 'pipe timeout' },
          face: { state: 'healthy' },
          ambientSensor: { state: 'unavailable', reason: 'no sensor' },
        }}
        loading={false}
      />,
    );
    const issues = screen.getAllByRole('listitem').map((item) => item.textContent);
    expect(issues.join(' ')).toContain('pipe timeout');
    expect(issues.join(' ')).toContain('no sensor');
    expect(screen.getByText(t('overview.state.iotService'))).toBeInTheDocument();
    expect(screen.getByText(t('overview.state.ambientService'))).toBeInTheDocument();
  });
});
