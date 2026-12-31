import type { ReactNode } from 'react';
import { Icon } from './icons';
import { cx } from './cx';

export interface AccordionProps {
  /** The always-visible line people read before deciding to open it. */
  summary: ReactNode;
  children: ReactNode;
  /** Opens by default when the content is the answer, not help. */
  defaultOpen?: boolean;
  /** Identifier for external `aria-controls` or tests. */
  id?: string;
  className?: string;
}

/**
 * Accordion: `details`/`summary` with the hairline design language.
 *
 * Prefer native markup to a `<div role="button">`: `<summary>` is focusable,
 * handles Enter/Space, is announced as "reveal," and works with browser find.
 * A JS accordion rebuilds these behaviors less reliably. CSS handles what the
 * native element does not: the `▸` marker and house spacing.
 *
 * No shadow or new plane: a 1 px `--hairline` separates the summary and body.
 */
export function Accordion({
  summary,
  children,
  defaultOpen = false,
  id,
  className,
}: AccordionProps) {
  return (
    <details id={id} className={cx('mc-accordion', className)} open={defaultOpen || undefined}>
      <summary className="mc-accordion__summary">
        <span className="mc-accordion__chev" aria-hidden="true">
          <Icon name="chevron-right" size={12} />
        </span>
        <span>{summary}</span>
      </summary>
      <div className="mc-accordion__body">{children}</div>
    </details>
  );
}

export default Accordion;
