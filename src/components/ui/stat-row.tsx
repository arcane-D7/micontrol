/**
 * StatRow: the label/value row duplicated 87 times across 23 tabs.
 *
 * Anatomy (spec §1.3): 12-13 px `--ink-muted` label on the left, 15 px
 * tabular value aligned right, and a unit in `--ink-dim` at 0.85em. `hint` is
 * the secondary caption (for example, "95% of factory capacity").
 *
 * `unit`/`empty`/`className` come from the theme-core API. The merge keeps both
 * sets (`dim` in the POC and `empty` in the theme mean the same thing).
 */

import type { ReactNode } from 'react';

export interface StatRowProps {
  label: ReactNode;
  value: ReactNode;
  /** Unit in `--ink-dim` at 0.85em (never attach directly to the number). */
  unit?: string;
  /** Secondary caption to the right of the value. */
  hint?: ReactNode;
  /** Icon to the left of the label (20 px). */
  icon?: ReactNode;
  /** Value in `--font-mono` (voltages, watts). */
  mono?: boolean;
  /** Value in `--ink-dim`, for "not exposed by the hardware." */
  dim?: boolean;
  /** "No reading" state: value in `--ink-dim`, normal weight. */
  empty?: boolean;
  className?: string;
}

export function StatRow({
  label,
  value,
  unit,
  hint,
  icon,
  mono,
  dim,
  empty,
  className,
}: StatRowProps) {
  const valueClasses = ['mc-stat__v'];
  if (mono) valueClasses.push('mc-stat__v--mono');
  if (dim || empty) valueClasses.push('mc-stat__v--dim');

  const classes = ['mc-stat'];
  if (empty) classes.push('mc-stat--empty');
  if (className) classes.push(className);

  return (
    <div className={classes.join(' ')}>
      <span className="mc-stat__k">
        {icon}
        {label}
      </span>
      <span className="mc-stat__right">
        <span className={valueClasses.join(' ')}>{value}</span>
        {unit && <span className="mc-stat__unit">{unit}</span>}
        {hint && <span className="mc-stat__hint">{hint}</span>}
      </span>
    </div>
  );
}

/** StatGroup: groups rows with a hairline between them. */
export interface StatGroupProps {
  children: ReactNode;
  className?: string;
}

export function StatGroup({ children, className }: StatGroupProps) {
  return (
    <div className={className ? `mc-stat-group ${className}` : 'mc-stat-group'}>{children}</div>
  );
}

export default StatRow;
