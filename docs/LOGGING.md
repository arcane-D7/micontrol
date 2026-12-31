# Logging

This guide describes current log locations and the main diagnostics. The historic investigation behind earlier logging changes is archived in `docs/audit/`; it is not the current logging specification.

## Locations

| Process or data | Location | Notes |
| --- | --- | --- |
| App | `%LOCALAPPDATA%\MiControl\logs\tauri-app.log` | Main app log, rotated at 8 MiB with seven rotated files retained. |
| Elevated helper | `%LOCALAPPDATA%\MiControl\logs\tauri-app-helper.log` | Separate helper log. |
| Development trace | `%LOCALAPPDATA%\MiControl\logs\tauri-dev-trace.log` | Development diagnostics. |
| User-facing errors | `%LOCALAPPDATA%\MiControl\logs\errors.log` | Error records with bounded retention. |
| Session marker | `%LOCALAPPDATA%\MiControl\logs\session.marker` | Lifecycle state used to identify an abnormal prior exit. |
| Bridge service | `%PROGRAMDATA%\MiControl\logs\bridge.log` | SYSTEM service log. |
| Bridge watchdog | `%PROGRAMDATA%\MiControl\logs\watchdog.log` | Process/UI health and relaunch events. |
| Panic record | `%LOCALAPPDATA%\MiControl\crashdumps\panic-<utc>-<pid>.txt` | Written by the panic hook before normal logging. |
| Recovery note | `%LOCALAPPDATA%\MiControl\recovery-note.txt` | Startup recovery context after an abnormal session. |

## Rotation and interpretation

App and service logs are size-rotated. For the app log, `.1` is the newest rotated file and `.7` the oldest retained file. WARN and ERROR deduplication can summarize repeated messages, so a visible line count is not necessarily the underlying event count. Use the subsystem's detailed evidence where available, such as bridge request records, rather than treating a summarized app log as a complete event ledger.

`session.marker` distinguishes a clean shutdown from a process that disappeared without completing shutdown. A missing clean marker can result from a crash, forced termination, installer activity, or power loss; correlate it with the panic record and watchdog/install logs before concluding that it was a crash.

## Quick checks

PowerShell, follow the app log:

```powershell
Get-Content "$env:LOCALAPPDATA\MiControl\logs\tauri-app.log" -Tail 200 -Wait
```

Search the app log for panic and session evidence:

```powershell
Select-String -Path "$env:LOCALAPPDATA\MiControl\logs\tauri-app.log" -Pattern 'PANIC:|previous session|shutdown initiated'
Get-Content "$env:LOCALAPPDATA\MiControl\logs\session.marker"
```

For crash recovery, see [crash-reporting.md](crash-reporting.md). Preserve relevant rotated logs, panic records, recovery notes, and watchdog records before reinstalling or cleaning diagnostic data.

## Implementation references

- Rotation: `src-tauri/src/util/log_rotation.rs`.
- App log routing: `src-tauri/src/debug_log.rs`.
- Session markers: `src-tauri/src/util/session_marker.rs`.
- Crash recovery: `src-tauri/src/hw/crash_recovery.rs` and `src-tauri/src/bin/micontrol_bridge.rs`.
