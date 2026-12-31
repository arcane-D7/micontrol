# MiControl architecture

## System map

MiControl is a Windows 10/11 desktop application built with Tauri v2, React, TypeScript, and Rust. The React frontend calls registered Rust commands through Tauri IPC. Rust modules own hardware access, Windows integrations, persistence, and service communication.

```text
React UI (src/) -> Tauri commands (src-tauri/src/commands/) -> Rust domain modules
                                                            |-- Windows APIs, WMI, registry, HID
                                                            |-- MiControlBridge service (privileged commands)
                                                            `-- ecram_service / IoTDriver (limited EC access)
Static setup shell -> versioned payload -> installed app and services
```

## Frontend

- `src/pages/` contains feature pages and tabs; shared UI and dialog primitives live in `src/components/`.
- `src/hooks/` contains stateful frontend integrations, including hardware-facing hooks.
- `src/i18n/` and `src/hooks/useI18n.ts` provide the four supported UI locales.
- Vite builds the web frontend bundled by Tauri.

## Rust backend map

The inventory below describes current module boundaries, not every file. The source tree is authoritative.

- `src-tauri/src/commands/`: Tauri command surfaces grouped into AI, credentials, cross-device, Face Unlock, hardware, hotkeys, privacy, and system commands. `lib.rs` registers the handlers.
- `src-tauri/src/hw/`: domain implementations. Key areas include `battery`, `charging`, `display`, `display_off`, `audio`, `color_calibration`, `touchpad`, `hotkeys/`, `performance`, `power_listener`, `osd`, `driver_catalog`, and `crash_recovery`.
- `src-tauri/src/util/`: shared logging, errors, persistence, process, security, and Windows handle utilities.
- `src-tauri/src/bin/`: service and helper binaries, including `micontrol_bridge` and `ecram_service`.
- `src-tauri/shell/`: independent static setup-shell crate. It is not the versioned payload.

## Privileged and hardware paths

### MiControlBridge

The unprivileged desktop app sends authenticated requests to the `MiControlBridge` Windows service over its named pipe. Privileged work is dispatched through the bridge, with HMAC authentication and replay protections. The product policy is zero UAC: the app must not fall back to a Windows consent prompt. Dangerous actions require an explicit confirmation in MiControl's own UI before dispatch.

### Embedded controller

WMI and Windows APIs cover many reads and controls. The `ecram_service` binary is deployed under the driver-required `IoTService.exe` name and proxies the limited IoTDriver IOCTL access through `\\.\pipe\ecram_service`. Access is constrained by the driver and pipe authorization; this is not general EC RAM access. Firmware support and readback determine whether a requested hardware setting actually applies.

### Installer and updater

The static `MiControl_Setup.exe` shell is stable across releases. It applies the signed versioned payload zip. `latest.json` points to the payload, not the NSIS fallback. See [installer-decoupling.md](installer-decoupling.md) and [release.md](release.md).

## Resilience and diagnostics

The app writes logs under `%LOCALAPPDATA%\MiControl\logs`; bridge and watchdog logs use `%PROGRAMDATA%\MiControl\logs`. Panic records and recovery behavior are documented in [crash-reporting.md](crash-reporting.md). See [LOGGING.md](LOGGING.md) for log locations and interpretation.

## Hardware feature development

Use [Adding a Hardware Feature](adding-a-hardware-feature.md) for the contribution pattern. For historical investigations, see [INDEX.md](INDEX.md); dated audit reports are not current implementation specifications.
