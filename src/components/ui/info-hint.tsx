import { useEffect, useId, useRef, useState } from 'react';
import { Icon } from './icons';
import { cx } from './cx';

export interface InfoHintProps {
  /** What the control does beyond its label. Keep it brief and avoid repeating the label. */
  label: string;
  /** Accessible trigger name when it is not associated with a visible label. */
  buttonLabel?: string;
  /**
   * Defaults to `right`: the trigger sits at the end of a label, with text on
   * the left, so the panel opens in the empty space instead of covering the
   * control being explained. Use `bottom` for rows with buttons on the right.
   */
  side?: 'top' | 'bottom' | 'right' | 'left';
  className?: string;
}

/**
 * InfoHint, the "i" for a control whose meaning does not fit in its label.
 *
 * This is not a `Tooltip`: `Tooltip` is hover-first and is for *one* number or
 * name. This opens on **click and keyboard focus** (never hover alone), closes
 * with Escape or an outside click, and links to the trigger with
 * `aria-describedby` while open, so screen readers announce the explanation
 * and keyboard users get it when tabbing to the "i".
 *
 * House rule: at most one hint per control. If the explanation needs steps or
 * a diagram, use an `Accordion` instead.
 */
export function InfoHint({ label, buttonLabel, side = 'right', className }: InfoHintProps) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLSpanElement>(null);
  /**
   * The focus that opens the panel is followed by a click. Without this guard,
   * the first click on an unfocused button would open and close it immediately
   * (focus opens, click toggles closed). Mark focus and ignore the following click.
   */
  const openedByFocus = useRef(false);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
        openedByFocus.current = false;
      }
    };
    document.addEventListener('pointerdown', onPointerDown);
    return () => document.removeEventListener('pointerdown', onPointerDown);
  }, [open]);

  return (
    <span
      ref={rootRef}
      className={cx('mc-infohint', className)}
      onKeyDown={(e) => {
        if (e.key === 'Escape' && open) {
          e.stopPropagation();
          setOpen(false);
          openedByFocus.current = false;
        }
      }}
    >
      <button
        type="button"
        className="mc-infohint__btn"
        aria-label={buttonLabel ?? label}
        aria-expanded={open}
        aria-describedby={open ? id : undefined}
        onClick={() => {
          if (openedByFocus.current) {
            openedByFocus.current = false;
            return;
          }
          setOpen((v) => !v);
        }}
        onFocus={() => {
          if (!open) {
            openedByFocus.current = true;
            setOpen(true);
          }
        }}
        onBlur={() => {
          openedByFocus.current = false;
          setOpen(false);
        }}
      >
        <Icon name="info" size={14} />
      </button>
      <span
        id={id}
        role="tooltip"
        className="mc-infohint__panel"
        data-open={open ? 'true' : 'false'}
        data-side={side}
        aria-hidden={open ? undefined : true}
      >
        {label}
      </span>
    </span>
  );
}

export default InfoHint;
