# Crash reporting and recovery

MiControl separates local crash evidence and recovery from optional remote telemetry. Local recovery works without a Sentry DSN or telemetry consent. Remote reporting, if configured, remains subject to the app's consent policy.

## Local panic record

The Rust panic hook writes a crash record before attempting normal logger output:

```text
%LOCALAPPDATA%\MiControl\crashdumps\panic-<utc>-<pid>.txt
```

The record contains the panic message, source location when available, and backtrace. It is local diagnostic data and is not itself a remote report.

## Windows Error Reporting dumps

MiControl registers per-user WER LocalDumps settings under `HKCU` for the application. This lets Windows Error Reporting write process dumps under the configured local crash-dump location when a supported application crash occurs. Registration is read back for verification. A panic text record and a WER process dump are different artifacts; a panic does not guarantee that WER produced a dump.

## Startup recovery note

After an abnormal prior session, the app may write `%LOCALAPPDATA%\\MiControl\\recovery-note.txt`. This note records recovery context for the next launch. Check it alongside the panic record, session marker, and logs; do not treat a recovery note by itself as proof of a new crash.

## Bridge watchdog

The bridge watchdog checks for the application process every 10 seconds. It requires two consecutive missed process checks before considering relaunch, so the confirmation window is approximately 10 to 20 seconds after process loss. Startup grace and UI-health checks remain in effect. The two-miss rule prevents a single transient observation from immediately triggering recovery.

## Investigation steps

1. Preserve `%LOCALAPPDATA%\\MiControl\\crashdumps\\`, `recovery-note.txt`, and the session marker.
2. Review `%LOCALAPPDATA%\\MiControl\\logs\\tauri-app.log` and the rotated files for `PANIC:` and previous-session messages.
3. Review `%PROGRAMDATA%\\MiControl\\logs\\watchdog.log` to distinguish a watchdog relaunch from an app crash.
4. Check for a WER dump separately. Its absence does not disprove a panic record.
5. Redact personal or sensitive content before sharing diagnostic artifacts.

## Optional Sentry reporting

Sentry integration is optional and is inactive when no DSN is configured. Frontend reporting also requires telemetry consent. See [privacy policy versioning](privacy-policy-versioning.md) and the in-app Privacy settings for consent controls. Do not assume that local panic files are uploaded to Sentry.
