/**
 * IconButton, 32×32 target with a 20 px glyph and 28 px hover circle
 * (`--accent-soft`, 120 ms). Spec §5.8.
 *
 * The current ⓘ is 16 px with 1.76:1 contrast and is the only access point
 * to the charge limit explanation. 32 px is the house minimum (WCAG 2.5.8 asks 24).
 */

import { Icon, type IconName } from './icons';

export interface IconButtonProps {
  icon: IconName;
  /** Accessible name; the SVG is always `aria-hidden`. */
  label: string;
  onClick: () => void;
  disabled?: boolean;
  /** Toggle button (for example, when already open). */
  pressed?: boolean;
  /** Compact 28 px variant (16 px glyph) for tight rows, such as the sidebar theme toggle. */
  size?: 'default' | 'compact';
  /** Tooltip; defaults to `label`. */
  title?: string;
}

export function IconButton({
  icon,
  label,
  onClick,
  disabled,
  pressed,
  compact,
  title,
}: IconButtonProps) {
  return (
    <button
      type="button"
      className={compact ? 'mc-iconbtn mc-iconbtn--sm' : 'mc-iconbtn'}
      aria-label={label}
      title={title ?? label}
      aria-pressed={pressed}
      disabled={disabled}
      onClick={onClick}
    >
      <Icon name={icon} size={compact ? 16 : 20} />
    </button>
  );
}
