import Switch from './ui/switch';

interface ToggleRowProps {
  label: string;
  desc?: string;
  /** Hidden control context, shown as an "i" beside the label. */
  hint?: string;
  hintLabel?: string;
  checked: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
}

/**
 * ToggleRow is now a row using the `Switch` primitive (the single control owner).
 * The API is unchanged: `label`/`desc`/`checked`/`onChange`/`disabled`.
 */
export default function ToggleRow({
  label,
  desc,
  hint,
  hintLabel,
  checked,
  onChange,
  disabled,
}: ToggleRowProps) {
  return (
    <Switch
      label={label}
      desc={desc}
      hint={hint}
      hintLabel={hintLabel}
      checked={checked}
      onChange={onChange}
      disabled={disabled}
    />
  );
}
