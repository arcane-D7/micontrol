/**
 * Segmented, a limit selector for 40/50/60/70/80/100 (spec §5.4, §5.6.3).
 *
 * Contrast: selected = `--accent-soft` + `--accent-ink` + 1 px
 * `--accent` (5.81:1); unselected = `--surface-2` + `--ink-muted`;
 * hover = `--hairline-2`. **Never** use `--accent` as a background with white
 * text (that gives 3.59:1).
 *
 * Keyboard: left/right arrows move and select (roving tabindex), Home/End go
 * to the ends. `disabledReason` fills the current gap: the group is not inert
 * without explanation; it shows the reason and a way to act.
 */

import { useId, useRef } from 'react';
import { InfoHint } from './info-hint';

export interface SegmentedOption {
  value: number;
  label: string;
  /** Badge inside the item (for example, "recommended"). */
  badge?: string;
}

export interface SegmentedProps {
  label?: string;
  /** Meaning not conveyed by the label, shown in an "i" beside the name. */
  hint?: string;
  hintLabel?: string;
  options: SegmentedOption[];
  value: number;
  onChange: (value: number) => void;
  /** While saving to EC, the selected item stays visible but cannot be selected again. */
  pending?: boolean;
  /** When set, the group is disabled **with a reason** (no dead clicks). */
  disabledReason?: string;
  /** Disabled without a written reason (theme-core API). */
  disabled?: boolean;
  /** Accessible name when there is no visible `label`. */
  ariaLabel?: string;
  /** Click a disabled item to apply it and enable the master switch (one gesture). */
  onDisabledSelect?: (value: number) => void;
  /** Click the reason shown below the group. */
  onDisabledClick?: () => void;
}

export function Segmented({
  label,
  hint,
  hintLabel,
  options,
  value,
  onChange,
  pending,
  disabledReason,
  disabled: disabledProp,
  ariaLabel,
  onDisabledSelect,
  onDisabledClick,
}: SegmentedProps) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const labelId = useId();
  const disabled = Boolean(disabledReason) || Boolean(disabledProp);
  const currentIndex = Math.max(
    0,
    options.findIndex((o) => o.value === value),
  );

  const move = (delta: number) => {
    if (disabled || pending) return;
    const next = (currentIndex + delta + options.length) % options.length;
    onChange(options[next].value);
    refs.current[next]?.focus();
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') {
      e.preventDefault();
      move(1);
    } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
      e.preventDefault();
      move(-1);
    } else if (e.key === 'Home') {
      e.preventDefault();
      move(-currentIndex);
    } else if (e.key === 'End') {
      e.preventDefault();
      move(options.length - 1 - currentIndex);
    }
  };

  return (
    <div className={`mc-seg${disabled ? ' mc-seg--disabled' : ''}`}>
      {label && (
        <div className="mc-seg__label mc-label-with-hint">
          {/* Keep the `id` on the text, not the container. Otherwise the radiogroup's
              accessible name would include the InfoHint button. */}
          <span id={labelId}>{label}</span>
          {hint && <InfoHint label={hint} buttonLabel={hintLabel} />}
        </div>
      )}
      <div
        className="mc-seg__group"
        role="radiogroup"
        aria-labelledby={label ? labelId : undefined}
        aria-label={label ? undefined : ariaLabel}
        aria-busy={pending || undefined}
        onKeyDown={onKeyDown}
      >
        {options.map((opt, i) => {
          const selected = opt.value === value;
          return (
            <button
              key={opt.value}
              ref={(el) => {
                refs.current[i] = el;
              }}
              type="button"
              role="radio"
              aria-checked={selected}
              tabIndex={selected ? 0 : -1}
              className={`mc-seg__item${selected ? ' mc-seg__item--on' : ''}`}
              disabled={pending}
              onClick={() => {
                if (disabled) {
                  onDisabledSelect?.(opt.value);
                  return;
                }
                onChange(opt.value);
              }}
            >
              <span className="mc-seg__value">{opt.label}</span>
              {opt.badge && <span className="mc-seg__badge">{opt.badge}</span>}
            </button>
          );
        })}
      </div>
      {disabledReason && (
        <button type="button" className="mc-seg__reason" onClick={onDisabledClick}>
          {disabledReason}
        </button>
      )}
    </div>
  );
}

export default Segmented;
