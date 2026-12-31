/**
 * Formatting for the Overview tab.
 *
 * Inherit the Battery tab's rules (`src/lib/format.ts`): `null`/`0` never
 * produce a false number; they return `,`. The difference is locale: the
 * overview is the only surface showing CPU, RAM, disk, and network together,
 * so "952.9 GB" beside "17,37 V" would read as two languages. Use the active
 * locale throughout, with a nonbreaking space before units.
 */

import { getLanguage } from '../../hooks/useI18n';

const NBSP = '\u00a0';

/** Placeholder for values not reported by the hardware. */
export const EMPTY = '–';

function formatter(digits: number): Intl.NumberFormat {
  try {
    return new Intl.NumberFormat(getLanguage(), {
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
    });
  } catch {
    return new Intl.NumberFormat('en', {
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
    });
  }
}

/** `1234.5` → `1 234,5` (locale activo). `null`/`NaN` → `,`. */
export function fmtNumber(value: number | null | undefined, digits = 0): string {
  if (value == null || !Number.isFinite(value)) return EMPTY;
  return formatter(digits).format(value);
}

/** Value and unit separated by a nonbreaking space: `16${NBSP}GB`. */
export function fmtUnit(value: number | null | undefined, unit: string, digits = 0): string {
  if (value == null || !Number.isFinite(value)) return EMPTY;
  return `${formatter(digits).format(value)}${NBSP}${unit}`;
}

/** Text already formatted by the backend, or `,`. */
export function fmtText(value: string | null | undefined): string {
  const trimmed = value?.trim();
  return trimmed ? trimmed : EMPTY;
}

/**
 * Seconds to `3 d 4 h` / `4 h 12 min` / `<1 min`.
 *
 * The abbreviations (`d`, `h`, `min`) are shared by all four app locales,
 * so they stay outside i18n; translating `d` would create inconsistency.
 */
export function fmtUptime(totalSecs: number | null | undefined): string {
  if (totalSecs == null || !Number.isFinite(totalSecs) || totalSecs < 0) return EMPTY;
  const days = Math.floor(totalSecs / 86_400);
  const hours = Math.floor((totalSecs % 86_400) / 3_600);
  const minutes = Math.floor((totalSecs % 3_600) / 60);
  if (days > 0) return hours > 0 ? `${days} d ${hours} h` : `${days} d`;
  if (hours > 0) return minutes > 0 ? `${hours} h ${minutes} min` : `${hours} h`;
  if (minutes > 0) return `${minutes} min`;
  return '<1 min';
}

/** `2026-07-24` → `24/07/2026` (ordem do locale activo). */
export function fmtIsoDate(iso: string | null | undefined): string {
  if (!iso) return EMPTY;
  const [y, m, d] = iso.split('-').map(Number);
  if (!y || !m || !d) return EMPTY;
  const date = new Date(Date.UTC(y, m - 1, d));
  if (Number.isNaN(date.getTime())) return EMPTY;
  try {
    return new Intl.DateTimeFormat(getLanguage(), {
      day: '2-digit',
      month: '2-digit',
      year: 'numeric',
      timeZone: 'UTC',
    }).format(date);
  } catch {
    return iso;
  }
}

/** `3120` × `2080` → `3120 × 2080`. `0` (unread) → `,`.
 *
 * Intentionally no thousands separator: a resolution is not a quantity
 * ("3,120" reads as three point twelve).
 */
export function fmtResolution(width: number, height: number): string {
  if (!width || !height) return EMPTY;
  return `${width} × ${height}`;
}
