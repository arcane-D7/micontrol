/**
 * Card: hairline surface, 1 px, 12 px radius, **no shadow** (spec §2.4/§3.1).
 *
 * No `style={{}}`: the wave 1 rule forbids inline styles in `components/ui/`.
 * The title is a real `h2` (the app currently has `h1=h2=h3=0`).
 *
 * `icon`/`meta`/`footer`/`selectable`/`selected`/`loading` come from the
 * theme-core API and remain available for consumers. They render only when
 * requested; the battery card continues to use `title`+`action`.
 */

import type { ReactNode } from 'react';

export interface CardProps {
  /** Sentence-case title, 13 px 600. No uppercase or tracking. */
  title?: ReactNode;
  icon?: ReactNode;
  /** Action to the right of the title (for example, an `IconButton` for help). */
  action?: ReactNode;
  /** Metadata to the right (badge, "updated 12 s ago"). */
  meta?: ReactNode;
  children?: ReactNode;
  footer?: ReactNode;
  /** Makes the card a button (card deck / mode). */
  selectable?: boolean;
  selected?: boolean;
  loading?: boolean;
  className?: string;
  /** Marks the card as "no reading"; the top hairline becomes `--warning`. */
  stale?: boolean;
  id?: string;
  onClick?: () => void;
  'aria-label'?: string;
}

export function Card({
  title,
  icon,
  action,
  meta,
  children,
  footer,
  selectable,
  selected,
  loading,
  className,
  stale,
  id,
  onClick,
  'aria-label': ariaLabel,
}: CardProps) {
  const classes = ['mc-card'];
  if (stale) classes.push('mc-card--stale');
  if (selectable) classes.push('mc-card--selectable');
  if (selected) classes.push('mc-card--selected');
  if (loading) classes.push('mc-card--loading');
  if (className) classes.push(className);

  const content = (
    <>
      {(title || action || meta || icon) && (
        <div className="mc-card__head">
          {icon && <span className="mc-card__icon">{icon}</span>}
          {title && <h2 className="mc-card__title">{title}</h2>}
          {meta && <span className="mc-card__meta">{meta}</span>}
          {action && <div className="mc-card__action">{action}</div>}
        </div>
      )}
      {children}
      {footer && <div className="mc-card__footer">{footer}</div>}
    </>
  );

  if (selectable || onClick) {
    return (
      <button
        type="button"
        className={classes.join(' ')}
        id={id}
        aria-label={ariaLabel}
        aria-pressed={selectable ? Boolean(selected) : undefined}
        onClick={onClick}
      >
        {content}
      </button>
    );
  }

  return (
    <section className={classes.join(' ')} id={id} aria-label={ariaLabel}>
      {content}
    </section>
  );
}

export default Card;
