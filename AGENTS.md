# Repository Agent Rules: miPC/micontrol

## Project Type

Tauri v2 + React/TypeScript desktop application with a Rust backend and a Vite web frontend. Windows 11, per-machine install. Version lives in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`, kept in sync by `node scripts/sync-version.cjs <version>`.

## Architecture

- `src-tauri/`: Rust backend, Tauri configuration, native APIs
- `src-tauri/src/hw/`: hardware abstraction layer:
  - `battery.rs`: battery health and AC adapter via WMI; single-flight snapshot with age
  - `display.rs`, `display_off.rs`: brightness, HDR, ICC; screen off without Modern Standby (persisted topology in `%LOCALAPPDATA%\MiControl\screen_off_state.bin`)
  - `ecram.rs`: EC RAM via IoTDriver.sys IOCTLs + named-pipe client for the custom `IoTService.exe`
  - `iotservice.rs`: IoT device info over EC commands with registry/WMI/cache fallback
  - `fan.rs`, `performance.rs`: fan speed and performance modes (WMI MIFS + EC WMAA, readback verified)
  - `wmi_ec.rs`: WMI EC read/write (`MICommonInterface`, `root\WMI`)
  - `osd.rs`: native Win32 GDI OSD pill (brightness, microphone, performance, keyboard, power On/Off Charge banner)
  - `power_listener.rs`: hidden message window for `GUID_LIDSWITCH_STATE_CHANGE` and `GUID_ACDC_POWER_SOURCE`
  - `iot_events.rs`: AC/DC and charging transitions, OSD and hooks (the 5 s tick is a safety net; notifications drive the banner)
  - `crash_recovery.rs`: Restart Manager, per-user WER `LocalDumps`, abnormal-start note
  - `hotkeys/`: low-level keyboard hook, Raw Input, Xiaomi key remapper
  - `charging.rs`, `adapter_power.rs`, `thermal.rs`, `touchpad.rs`, `privacy.rs`, `nfc_pairing.rs`, `driver_prepare.rs`, `driver_update.rs`
- `src-tauri/src/elev_bridge.rs`: elevation ladder: MiControlBridge named pipe only, never a UAC prompt; HMAC-signed requests
- `src-tauri/src/bin/micontrol_bridge.rs`: LocalSystem service: elevated command pipe, watchdog (10 s poll, relaunch after 2 missed polls), update installer
- `src-tauri/src/bin/ecram_service.rs`: custom IoTService.exe replacement (Windows service + named pipe + IOCTL proxy; 4-phase EC command protocol, 16 cmd_ids)
- `src-tauri/src/bin/micontrol_face_svc.rs`: Face Unlock LocalSystem service (ONNX, `face` cargo feature)
- `src-tauri/src/util/`: `panic.rs` (panic hook + durable crash record), `session_marker.rs`, `log_rotation.rs`, `log_ratelimit.rs`, `fixed_pool.rs`, `win_service.rs`
- `src-tauri/shell/`: static setup shell (`micontrol-setup` crate, own `shell-release` profile); see `docs/installer-decoupling.md`
- `src/`: React frontend (Vite, lazy-loaded tabs); `src/components/ui/` is the shared UI kit; `src/i18n/{pt,en,es,fr}.json`
- Docs map: `docs/INDEX.md` (living docs vs audit, reverse-engineering, notes, archive)

### Key hardware interfaces

| Interface                                    | Purpose                                                         | Status                             |
| -------------------------------------------- | --------------------------------------------------------------- | ---------------------------------- |
| WMI (`MICommonInterface`, root\WMI)          | Performance mode, battery health, fan RPM, adapter power (ADPW) | Working                            |
| WMI WMAA (`wmaa`)                            | EC writes; needs elevation, routed through the bridge           | Working (writes via bridge)        |
| IoTDriver.sys IOCTLs (`0x22E000`/`0x22E004`) | EC RAM read/write                                               | Working via `ecram_service.exe`    |
| Named pipe `\\.\pipe\ecram_service`          | IPC with the custom IoTService.exe                              | Working                            |
| ERAM/SMA2 regions                            | AC adapter wattage, extra EC data                               | Not via driver; WMI fallback works |

### Logging

All file logs are size-rotated by `src-tauri/src/util/log_rotation.rs` (8 MiB, 3 rotations). Never open a log file with plain `OpenOptions::append`: use `log_rotation::append_line` (services) or the `RotatingFile` sink (`debug_log.rs`).

| Log file                                                    | Written by                     | Level |
| ----------------------------------------------------------- | ------------------------------ | ----- |
| `%LOCALAPPDATA%\MiControl\logs\tauri-app.log`               | `debug_log.rs` (installed app) | Info  |
| `%LOCALAPPDATA%\MiControl\logs\tauri-dev-trace.log`         | `debug_log.rs` (dev)           | Trace |
| `C:\ProgramData\MiControl\logs\bridge.log`                  | `micontrol_bridge.rs`          | :     |
| `C:\ProgramData\MiControl\logs\watchdog.log`                | `micontrol_bridge.rs`          | :     |
| `%LOCALAPPDATA%\MiControl\crashdumps\panic-<utc>-<pid>.txt` | `util/panic.rs` hook           | :     |

Background pollers must throttle repeated warnings (one per transition or per minute; see `hw/iot_events.rs`, `elev_bridge.rs`, `util/log_ratelimit.rs`).

### Poll cadence

| Source                                  | Interval | Note                                                                  |
| --------------------------------------- | -------- | --------------------------------------------------------------------- |
| `get_battery_info` (IoT events)         | 5 s      | AC decided by `GetSystemPowerStatus`; WMI only for charging and level |
| `get_battery_info` (frontend slow poll) | 10 s     | cached snapshot served while a query is in flight                     |
| IoT watchdog pipe probe                 | 30 s     | `RECOVERY_COOLDOWN` 300 s                                             |
| Bridge watchdog                         | 10 s     | relaunch after 2 consecutive missed polls                             |

### Policies (do not regress)

- **Zero UAC.** Every privileged operation goes through the MiControlBridge pipe. No `ShellExecuteExW("runas")`, no `relaunch_as_admin`. `scripts/check-uac-policy.mjs` (allowlist empty) fails the gate if `run_elevated(`, `ShellExecuteExW` or `runas` reappear in `src-tauri/src`.
- **Dangerous actions use the in-app modal.** `src/components/ui/confirm-dialog.tsx` (`ConfirmDialog`): Cancel focused first, Escape and backdrop cancel, destructive confirm only by click. Reversible toggles stay one click.
- **Comments in English**, explanatory but minimal. Delete comments that only narrate the code.
- **No em dash or en dash** (U+2014 / U+2013) in copy, comments or docs. Copy is PT-PT (pt/en/es/fr i18n files).
- **Honest state.** UI shows cached data with its age instead of an error for a transient state; warnings must not flood the log; readback before reporting success.
- **Commitlint**: Conventional Commits; the word `gap` is forbidden in subjects.
- **Hardware safety**: never change Secure Boot or BCD, never flash BIOS/ME/EC, never fake Xiaomi process identities, no driver signing workarounds.

## Commands

```bash
pnpm install                                      # frozen lockfile in CI
pnpm run tauri dev                                # Vite + Tauri dev
pnpm run tauri build -f face                      # desktop build (needs TAURI_SIGNING_PRIVATE_KEY to finish signing)
CARGO_BUILD_JOBS=4 node scripts/health-check.mjs  # full gate, 22 checks (4 jobs required)
CARGO_BUILD_JOBS=4 node scripts/health-check.mjs --step=test-rust   # single step
node scripts/sync-version.cjs <version>           # bump version everywhere
```

`CARGO_BUILD_JOBS=4` is required: with default parallelism the Rust test link step dies with `memory allocation ... failed` or paging file errors.

Rust-only:

```bash
cargo check --manifest-path src-tauri/Cargo.toml
cargo build --manifest-path src-tauri/Cargo.toml --release --bin ecram_service
cargo build -p micontrol-setup --profile shell-release   # static setup shell, from src-tauri/
```

## Health gate (22 checks)

`scripts/health-check.mjs` is the single source of truth, shared by local and CI: version, fmt, clippy, test-rust, test-network, tsc, lint, format, test-front, build, i18n, no-em-dash, handle-leaks, windowless-spawn, spawn-timeout, error-catalog, state-writes, service-calls, schtasks-calls, command-gates, uac-policy, toolchain.

## Installer and release

- Installer: decoupled static shell (`MiControl_Setup.exe`) + versioned payload (`MiControl_<ver>_payload.zip`, minisign signed) + `latest.json`; the NSIS `MiControl_<ver>_x64-setup.exe` stays as a manual fallback. See `docs/installer-decoupling.md` and `docs/release.md`.
- CI: `.github/workflows/ci.yml` is the merge gate (two jobs calling `health-check.mjs`); `.github/workflows/release.yml` builds and publishes on a `v*` tag push using `scripts/publish-release.ps1 -CiMode` on `windows-latest` (4 vCPU, 16 GB, `CARGO_INCREMENTAL=0`).
- `src-tauri/build.rs` builds the `cp` crate in its own target directory (`<target>/facecp`): a nested `cargo` sharing the outer target directory deadlocks on its build lock whenever `micontrol_facecp.dll` is not built yet, which is the normal case on a cold CI runner.
- `gh workflow run release.yml --ref main -f tag=vX.Y.Z -f dry_run=true` builds the dispatched ref without publishing. Publishing is idempotent: an existing release is edited and its assets re-uploaded with `--clobber`.
- Signing: self-signed Authenticode certificate (thumbprint in `src-tauri/tauri.conf.json`, PFX and password in repo secrets `WINDOWS_CERTIFICATE` and `WINDOWS_CERTIFICATE_PASSWORD`) plus the minisign updater key (`TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`).
- Local fallback: `powershell -ExecutionPolicy Bypass -File scripts/publish-release.ps1 -Version <v>` from the repo root (Windows PowerShell 5.1 is enough: the script is ASCII-only).
- Release notes: the GitHub release body is the CHANGELOG section of the released version (`scripts/extract-changelog.mjs`). Keep `### Highlights` at the top of that section.

## Validation

Before finishing executable code changes:

- `CARGO_BUILD_JOBS=4 node scripts/health-check.mjs` (22 checks) must pass.
- Frontend only: `pnpm run build`.
- Rust only: `cargo check --manifest-path src-tauri/Cargo.toml`.

## Editing rules

- `src/` is web, `src-tauri/src/` is Rust; IPC through Tauri commands only.
- **WORKING FORM comments** (`// WORKING FORM ... DO NOT MODIFY`) mark reverse-engineered, hardware-verified code. Do not change logic, API call patterns or buffer layouts there without re-testing on the device.
- `ecram.rs` pipe client talks to `ecram_service.exe` over `\\.\pipe\ecram_service`.
- `ecram_service.rs` must be deployed as `IoTService.exe` in the IoTDriver DriverStore directory to pass the driver security check.
- `iotservice.rs` falls back to registry/WMI/cache when EC commands fail; an unbound IoT chip returning WiFi timeouts is expected.

## Do not assume

- Do not assume this repository is Brainiak; do not apply its structure here.
- Do not assume monorepo or workspace boundaries beyond the `src-tauri/` members.
