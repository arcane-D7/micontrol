import Switch from './ui/switch';

interface ToggleSwitchProps {
  checked: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
  ariaLabel?: string;
  id?: string;
}

/**
 * ToggleSwitch uses the same `Switch` without the label-and-description row.
 * It preserves existing callers of this name; both owners of the control now
 * use a single implementation (`ui/switch`).
 */
export default function ToggleSwitch({
  checked,
  onChange,
  disabled,
  ariaLabel,
  id,
}: ToggleSwitchProps) {
  return (
    <Switch
      checked={checked}
      onChange={onChange}
      disabled={disabled}
      ariaLabel={ariaLabel}
      id={id}
      bare
    />
  );
}
