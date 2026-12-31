/**
 * Battery tab number formatting for pt-PT (spec §5.7).
 *
 * Rules:
 *   - decimal comma: `17,28 V`, never `17.28 V`;
 *   - non-breaking space between value and unit, so they never
 *     wrap onto separate lines;
 *   - `0` / `null` never produce a false number; return an empty string or `,`.
 *
 * `Intl.NumberFormat` is the source, with a manual fallback: a Node/WebView
 * without locale data falls back to `en` and returns `17.28`. The test covers both.
 */

const NBSP = '\u00a0';
const NO_DATA = 'N/A';

function commaSeparatorWorks(): boolean {
  try {
    return new Intl.NumberFormat('pt-PT', { minimumFractionDigits: 1 }).format(1.5) === '1,5';
  } catch {
    return false;
  }
}

const PT_OK = commaSeparatorWorks();

/** `17.28` → `17,28` (with the requested decimal places). */
export function formatDecimal(value: number, digits = 1): string {
  if (!Number.isFinite(value)) return NO_DATA;
  if (PT_OK) {
    return new Intl.NumberFormat('pt-PT', {
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
    }).format(value);
  }
  return value.toFixed(digits).replace('.', ',');
}

/** Millivolts → `17,28 V`. Returns `,` when no reading is available (<= 0). */
export function formatVoltage(mv: number | null | undefined): string {
  if (mv == null || mv <= 0) return NO_DATA;
  return `${formatDecimal(mv / 1000, 2)}${NBSP}V`;
}

/** Milliwatts → `65 W` (integer, as reported by the adapter). */
export function formatWatts(mw: number | null | undefined): string {
  if (mw == null || mw <= 0) return NO_DATA;
  return `${formatDecimal(mw / 1000, 0)}${NBSP}W`;
}

/** Milliwatt-hora → `68,2 Wh`. */
export function formatWh(mwh: number | null | undefined): string {
  if (mwh == null || mwh <= 0) return NO_DATA;
  return `${formatDecimal(mwh / 1000, 1)}${NBSP}Wh`;
}

/** Celsius → `31,4 °C`. */
export function formatCelsius(c: number | null | undefined): string {
  if (c == null) return NO_DATA;
  return `${formatDecimal(c, 1)}${NBSP}°C`;
}

/** Minutes → `1 h 20 min` / `45 min`; `null` → empty string. */
export function formatDuration(minutes: number | null | undefined): string {
  if (minutes == null || minutes < 0) return '';
  const h = Math.floor(minutes / 60);
  const m = Math.round(minutes % 60);
  if (h === 0) return `${m} min`;
  return m === 0 ? `${h} h` : `${h} h ${m} min`;
}

/** Percentage already rounded by the backend → `95%`. */
export function formatPercent(pct: number): string {
  return `${Math.round(pct)}%`;
}

export { NO_DATA as NO_DATA_LABEL };
