/**
 * Badge: pastel surface + readable text (spec §3.6, rule 1).
 *
 * `--x-soft` colors the background; `--x` colors the label. Pastels are never
 * text: none reach 4.5:1 on a light background. This is arithmetic, not taste.
 * `dot` adds a status marker; the label is still required (rule 6: never use
 * color alone). `icon`/`count` come from the theme-core API.
 */

import type { ReactNode } from 'react';
import { Icon, type IconName } from './icons';

export type BadgeTone = 'neutral' | 'success' | 'warning' | 'danger' | 'info' | 'accent';

export interface BadgeProps {
  tone?: BadgeTone;
  dot?: boolean;
  icon?: IconName;
  count?: number;
  className?: string;
  children: ReactNode;
}

export function Badge({ tone = 'neutral', dot, icon, count, className, children }: BadgeProps) {
  return (
    <span className={`mc-badge mc-badge--${tone}${className ? ` ${className}` : ''}`}>
      {dot && <span className="mc-badge__dot" aria-hidden="true" />}
      {icon && <Icon name={icon} size={13} />}
      {children}
      {typeof count === 'number' && <span className="mc-badge__count">{count}</span>}
    </span>
  );
}

export default Badge;
