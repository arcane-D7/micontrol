/**
 * Skeleton, **shaped like the content** (spec §5.5, state 1).
 *
 * Today's `BatteryInfo.tsx:50` draws a `height:120` `.skeleton`, a rectangle
 * that looks like nothing and jumps when data arrives. This skeleton draws the
 * hero (ring/number), three lines at 60/40/28%, and an 8 px bar, in the same
 * order and height as the real content (CLS 0).
 *
 * The shimmer animates every 1.6 s and is disabled by `prefers-reduced-motion`.
 */

import type { ReactNode } from 'react';

export interface SkeletonProps {
  shape?: SkeletonShape;
  /** `ring`: diameter. `block`: height. */
  size?: number;
  /** Width, as a number (px) or percentage. */
  width?: string | number;
}

export function Skeleton({ shape = 'line', size, width }: SkeletonProps) {
  if (shape === 'ring') {
    const d = size ?? 92;
    return (
      <span
        className="mc-skeleton mc-skeleton--ring"
        style={{ width: d, height: d }}
        aria-hidden="true"
      />
    );
  }

  if (shape === 'block') {
    return (
      <span
        className="mc-skeleton mc-skeleton--block"
        style={{ height: size ?? 40, width: width ?? '100%' }}
        aria-hidden="true"
      />
    );
  }

  return (
    <span
      className="mc-skeleton mc-skeleton--line"
      style={{ width: width ?? '100%' }}
      aria-hidden="true"
    />
  );
}

/** Battery card skeleton: hero + 3 lines + bar, matching the real layout. */
export function BatterySkeleton({ label }: { label: string }) {
  return (
    <div className="mc-batskeleton" role="status" aria-busy="true" aria-live="polite">
      <span className="mc-sr-only">{label}</span>
      <div className="mc-batskeleton__hero">
        <Skeleton shape="ring" size={92} />
        <div className="mc-batskeleton__lines">
          <Skeleton shape="line" width="60%" />
          <Skeleton shape="line" width="40%" />
          <Skeleton shape="line" width="28%" />
        </div>
      </div>
      <div style={{ height: 12 }} />
      <Skeleton shape="block" size={8} />
    </div>
  );
}

/** Theme alias: the shapes drawn by `Skeleton`. */
export type SkeletonShape = 'ring' | 'line' | 'block';

export interface SkeletonSwapProps {
  loading: boolean;
  /** Shape of the content that will appear. */
  fallback: ReactNode;
  children: ReactNode;
  /** "Reading battery"; the skeleton is the message for screen readers. */
  label?: string;
}

/** Swap without a pop: the fallback disappears when data arrives. */
export function SkeletonSwap({ loading, fallback, children, label }: SkeletonSwapProps) {
  if (loading) {
    return (
      <div className="mc-skeleton-swap" role="status" aria-busy="true" aria-live="polite">
        {label ? <span className="mc-sr-only">{label}</span> : null}
        {fallback}
      </div>
    );
  }
  return <div className="mc-skeleton-swap">{children}</div>;
}

export default Skeleton;
