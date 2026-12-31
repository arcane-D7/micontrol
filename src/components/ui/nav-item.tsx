import type { ReactNode } from 'react';
import { Icon, type IconName } from './icons';
import { cx } from './cx';

export interface NavItemProps {
  icon?: IconName;
  active?: boolean;
  onClick?: () => void;
  children: ReactNode;
  /** Counter or badge on the right. */
  trail?: ReactNode;
  className?: string;
  title?: string;
}

/**
 * NavItem: the sidebar destination. Active = `--surface-2` + hairline + `--ink`
 * + 600; the icon is the only accent. `aria-current="page"` replaces `.active`
 * as the screen reader contract.
 */
export function NavItem({
  icon,
  active,
  onClick,
  children,
  trail,
  className,
  title,
}: NavItemProps) {
  return (
    <button
      type="button"
      className={cx('mc-nav-item', className)}
      onClick={onClick}
      aria-current={active ? 'page' : undefined}
      title={title}
    >
      {icon ? <Icon name={icon} size={18} /> : null}
      <span className="mc-nav-item__label">{children}</span>
      {trail ? <span className="mc-nav-item__trail">{trail}</span> : null}
    </button>
  );
}

export interface NavGroupProps {
  label: string;
  children: ReactNode;
  className?: string;
}

/**
 * NavGroup: groups the 23 destinations into 5 groups (§4.3 #3).
 * Structural only: tabs-cognitive decides the groups.
 */
export function NavGroup({ label, children, className }: NavGroupProps) {
  return (
    <div className={cx('mc-nav-group', className)} role="group" aria-label={label}>
      <div className="mc-nav-group__label" aria-hidden="true">
        {label}
      </div>
      {children}
    </div>
  );
}

export default NavItem;
