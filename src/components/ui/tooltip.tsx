import { cloneElement, useEffect, useId, useRef, useState } from 'react';
import type { ReactElement } from 'react';
import { cx } from './cx';

export interface TooltipProps {
  /** Text that replaces the native `title=""`. */
  label: string;
  children: ReactElement<{ 'aria-describedby'?: string }>;
  /** Delay before opening (ms). 0 on keyboard focus. */
  delay?: number;
  side?: 'top' | 'bottom';
  className?: string;
}

/**
 * Tooltip: 24 px target, delay, `aria-describedby`.
 * No shadow: color contrast separates the planes (`--ink` on `--surface`).
 * This is what the 411 `title=""` attributes in Task Manager should be.
 */
export function Tooltip({ label, children, delay = 400, side = 'top', className }: TooltipProps) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const clear = () => {
    if (timer.current) {
      clearTimeout(timer.current);
      timer.current = null;
    }
  };

  useEffect(() => clear, []);

  const show = (immediate: boolean) => {
    clear();
    if (immediate) {
      setOpen(true);
      return;
    }
    timer.current = setTimeout(() => setOpen(true), delay);
  };

  const hide = () => {
    clear();
    setOpen(false);
  };

  return (
    <span
      className={cx('mc-tooltip', className)}
      onMouseEnter={() => show(false)}
      onMouseLeave={hide}
      onFocus={() => show(true)}
      onBlur={hide}
      onKeyDown={(e) => {
        if (e.key === 'Escape') hide();
      }}
    >
      {cloneElement(children, { 'aria-describedby': open ? id : undefined })}
      <span
        id={id}
        role="tooltip"
        className="mc-tooltip__bubble"
        data-open={open ? 'true' : 'false'}
        data-side={side}
        aria-hidden={open ? undefined : true}
      >
        {label}
      </span>
    </span>
  );
}

export default Tooltip;
