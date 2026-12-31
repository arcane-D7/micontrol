/**
 * Switch, a 40×22 `button role="switch"` with a thumb that stretches on press (spec §5.4).
 *
 * Replaces `ToggleRow` + `ToggleSwitch` (two owners for one control) and adds
 * the missing states: `pending` (while EC saves) and `disabledReason` (disabled
 * **with a visible reason**, instead of today's silent
 * `opacity:.4 + pointer-events:none`).
 *
 * `bare` + `ariaLabel` + `id` let the old (`ToggleSwitch`) wrappers keep
 * compiling against this single control owner.
 */

import { useId } from 'react';
import { InfoHint } from './info-hint';

export interface SwitchProps {
  label?: string;
  desc?: string;
  /** Meaning not conveyed by the label, shown in an "i" beside the name. */
  hint?: string;
  /** `aria-label` text for the "i" when the visible label is not enough. */
  hintLabel?: string;
  checked: boolean;
  onChange: (next: boolean) => void;
  /** While saving to hardware, the control accepts a click but does not repeat it. */
  pending?: boolean;
  disabled?: boolean;
  /** Shown when `disabled`: explains what to do, not just that it is unavailable. */
  disabledReason?: string;
  /** Control only, without the label and description row (`ToggleSwitch`). */
  bare?: boolean;
  /** Accessible name when there is no visible `label` (bare mode). */
  ariaLabel?: string;
  /** Control ID for external association. */
  id?: string;
}

export function Switch({
  label,
  desc,
  hint,
  hintLabel,
  checked,
  onChange,
  pending,
  disabled,
  disabledReason,
  bare = false,
  ariaLabel,
  id,
}: SwitchProps) {
  const generatedId = useId();
  const controlId = id ?? generatedId;
  const isDisabled = disabled || pending;

  const control = (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-labelledby={!bare && label ? controlId : undefined}
      aria-label={bare ? ariaLabel : undefined}
      aria-busy={pending || undefined}
      className={`mc-switch${checked ? ' mc-switch--on' : ''}${pending ? ' mc-switch--pending' : ''}`}
      disabled={isDisabled}
      onClick={() => onChange(!checked)}
    >
      <span className="mc-switch__thumb" />
    </button>
  );

  if (bare) return control;

  return (
    <div className="mc-switchrow">
      <div className="mc-switchrow__text">
        <div className="mc-switchrow__labelrow">
          <span className="mc-switchrow__label" id={controlId}>
            {label}
          </span>
          {hint && <InfoHint label={hint} buttonLabel={hintLabel} />}
        </div>
        {desc && <div className="mc-switchrow__desc">{desc}</div>}
        {isDisabled && disabledReason && (
          <div className="mc-switchrow__reason">{disabledReason}</div>
        )}
      </div>
      {control}
    </div>
  );
}

export default Switch;
