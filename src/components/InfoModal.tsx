import type { ReactNode } from 'react';
import Dialog from './ui/dialog';

interface Props {
  open: boolean;
  onClose: () => void;
  title: string;
  children: ReactNode;
}

/**
 * InfoModal is the existing help API, now built on the `Dialog` primitive.
 * Focus trapping, Escape handling, and focus restoration live in Dialog once
 * instead of being repeated. Visuals: an unblurred veil, hairline panel, no shadow.
 */
export default function InfoModal({ open, onClose, title, children }: Props) {
  return (
    <Dialog open={open} onClose={onClose} title={title}>
      {children}
    </Dialog>
  );
}

/** A single glossary row inside InfoModal. */
export function InfoRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="mc-info-row">
      <div className="mc-info-row__label">{label}</div>
      <div className="mc-info-row__body">{children}</div>
    </div>
  );
}

/** A section divider with optional title used inside InfoModal. */
export function InfoSection({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <div className="mc-info-section">
      {title && <div className="mc-info-section__title">{title}</div>}
      {children}
    </div>
  );
}
