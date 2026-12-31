/**
 * System log, the dedicated place for errors (the sidebar is NOT a log).
 *
 * Replaces the permanent red sidebar banner: the discreet footer button
 * (`IconButton` 32 px, `alert-triangle` glyph, "System log" label) opens this
 * panel with recent errors: the live `hardware.error` from the hardware hook
 * and the real `errors.log` written by the backend, read with the existing
 * `read_error_log` command (format `{rfc3339} [{target}] ERROR: {message}`,
 * 7-day retention).
 *
 * Each row has a timestamp, severity, and Copy button. No emoji or permanent
 * error text in navigation; the sidebar state is a neutral 32 px button that
 * takes warning color only while a live error exists.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getLanguage, t } from '../hooks/useI18n';
import { Dialog } from './ui/dialog';
import { Icon } from './ui/icons';
import { IconButton } from './ui/icon-button';
import { Badge } from './ui/badge';

interface LogEntry {
  /** Backend RFC-3339; `null` for the live entry (it is "now"). */
  ts: string | null;
  severity: string;
  message: string;
}

export interface SystemLogPanelProps {
  open: boolean;
  onClose: () => void;
  /** `hardware.error`, the live error from the hook, always the newest entry. */
  currentError?: string | null;
}

/** `{rfc3339} [{target}] ERROR: {message}`; see `util/error_log.rs`. */
const LINE_RE = /^(\S+)\s+\[([^\]]+)\]\s+([A-Z]+):\s(.*)$/;
const MAX_LINES = 100;

/** Parses `errors.log`; unrecognized lines are kept as raw text. */
export function parseErrorLog(raw: string): LogEntry[] {
  return raw
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const match = line.match(LINE_RE);
      if (!match) return { ts: null, severity: 'ERROR', message: line };
      return { ts: match[1], severity: match[3], message: match[4] };
    })
    .reverse(); // newest first
}

/** Puts the live error first unless it is already in the log. */
export function mergeCurrentError(entries: LogEntry[], currentError: string | null): LogEntry[] {
  if (!currentError) return entries;
  if (entries.some((e) => e.message === currentError)) return entries;
  return [{ ts: null, severity: 'ERROR', message: currentError }, ...entries];
}

async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Fallback for contexts without Clipboard API (this can also fail;
    // "Copied" appears only when the copy succeeds).
    const area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('readonly', '');
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    try {
      document.execCommand('copy');
    } finally {
      area.remove();
    }
  }
}

/** RFC-3339 to localized date and time; no timestamp means "Now". */
function fmtEntryTime(ts: string | null): string {
  if (!ts) return t('systemLog.now');
  const date = new Date(ts);
  if (Number.isNaN(date.getTime())) return ts;
  try {
    return new Intl.DateTimeFormat(getLanguage(), {
      dateStyle: 'short',
      timeStyle: 'medium',
    }).format(date);
  } catch {
    return ts;
  }
}

function severityTone(severity: string): 'danger' | 'warning' | 'neutral' {
  if (severity === 'ERROR') return 'danger';
  if (severity === 'WARN') return 'warning';
  return 'neutral';
}

export function SystemLogPanel({ open, onClose, currentError }: SystemLogPanelProps) {
  const [entries, setEntries] = useState<LogEntry[]>([]);
  const [copiedIndex, setCopiedIndex] = useState<number | null>(null);
  const copiedTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  // Read the log when the panel opens or the live error changes.
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    void (async () => {
      let parsed: LogEntry[] = [];
      try {
        const raw = await invoke<string>('read_error_log', { maxLines: MAX_LINES });
        parsed = parseErrorLog(raw ?? '');
      } catch (e) {
        // The command can fail if the log is unavailable; the live error remains visible.
        console.warn('[systemLog] read_error_log failed:', e);
      }
      if (!cancelled) setEntries(mergeCurrentError(parsed, currentError ?? null));
    })();
    return () => {
      cancelled = true;
    };
  }, [open, currentError]);

  // Clear the timer on unmount.
  useEffect(
    () => () => {
      if (copiedTimer.current !== null) clearTimeout(copiedTimer.current);
    },
    [],
  );

  const handleCopy = useCallback((entry: LogEntry, index: number) => {
    const text = entry.ts ? `${entry.ts} [${entry.severity}] ${entry.message}` : entry.message;
    void copyText(text).then(() => {
      setCopiedIndex(index);
      if (copiedTimer.current !== null) clearTimeout(copiedTimer.current);
      copiedTimer.current = setTimeout(() => setCopiedIndex(null), 1500);
    });
  }, []);

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={
        <>
          <Icon name="alert-triangle" size={16} /> {t('systemLog.title')}
        </>
      }
      size="lg"
      closeLabel={t('common.close')}
    >
      {entries.length === 0 ? (
        <p className="mc-note" role="status">
          {t('systemLog.empty')}
        </p>
      ) : (
        <ul className="mc-loglist">
          {entries.map((entry, index) => (
            <li className="mc-logrow" key={`${entry.ts ?? 'now'}-${index}`}>
              <span className="mc-logrow__time">{fmtEntryTime(entry.ts)}</span>
              <Badge tone={severityTone(entry.severity)}>{entry.severity}</Badge>
              <span className="mc-logrow__msg">{entry.message}</span>
              <span className="mc-logrow__action">
                <IconButton
                  icon="clipboard"
                  label={copiedIndex === index ? t('systemLog.copied') : t('systemLog.copy')}
                  onClick={() => handleCopy(entry, index)}
                />
              </span>
            </li>
          ))}
        </ul>
      )}
    </Dialog>
  );
}

export default SystemLogPanel;
