import { cx } from './cx';

export interface HairlineProps {
  /** 1 px `--hairline-2` (stronger separation, still no shadow). */
  strong?: boolean;
  tight?: boolean;
  className?: string;
}

/**
 * Hairline, the only separator between surfaces allowed by the house.
 * Resource order (theme-migration.md §2.6): space → `--surface-2` → hairline.
 */
export function Hairline({ strong, tight, className }: HairlineProps) {
  return (
    <hr
      className={cx(
        'mc-hairline',
        strong && 'mc-hairline--strong',
        tight && 'mc-hairline--tight',
        className,
      )}
    />
  );
}

export default Hairline;
