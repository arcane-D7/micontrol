export type ClassValue = string | false | null | undefined;

/** Concatenate classNames without dependencies (no clsx or tailwind-merge). */
export function cx(...values: ClassValue[]): string {
  return values.filter(Boolean).join(' ');
}
