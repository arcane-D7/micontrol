# MiControl

> Windows desktop controls and monitoring for Xiaomi laptops.

## Features

- **Hardware overview and controls:** live system and thermal data, brightness, HDR, audio, touchpad, keyboard backlight, charging limits, and performance profiles.
- **Zero-UAC elevation:** privileged operations go through the MiControlBridge service, never a Windows UAC prompt. Dangerous operations use MiControl's own confirmation dialog.
- **OSD banners:** performance mode, keyboard backlight, and power state, including On Charge and Off Charge. AC/DC notifications react immediately to the Windows power event; a slower poll remains as fallback.
- **Display off:** turns off the internal display without Modern Standby, saves the active display topology, restores it exactly, and recovers the saved state after an app restart.
- **Performance resilience:** reapplies the saved mode after AC/DC, lid, and resume transitions.
- **Crash recovery:** records panic details locally, registers per-user WER LocalDumps, and uses a bridge watchdog that probes at 10-second intervals and confirms two missed process checks before relaunch.
- **Battery care:** charge limit can be disabled again; the UI distinguishes configuration from measured charging behavior.
- **Keyboard remapping:** remaps AI and Xiaomi keys; changes that write the system scancode map require explicit confirmation.
- **Additional tools:** startup management, ICC color profiles, system optimization, task manager, driver workflows, cross-device integrations, optional Face Unlock, and optional AI assistance. Hardware and feature availability depends on the device and installed components.

## Install

Download the current installer from the [GitHub Releases page](https://github.com/arcane-D7/micontrol/releases). The release includes the stable `MiControl_Setup.exe` shell and a versioned signed payload. The versioned NSIS installer is retained as a fallback.

## Build and run

Requirements: Windows 10/11, stable Rust, Node.js 24+, pnpm 11.5.0, and the Windows SDK.

```bash
pnpm install
pnpm run tauri dev
```

Build the desktop application with `pnpm run tauri build`. The release shell is built separately with `cargo build -p micontrol-setup --profile shell-release`.

## Checks

The project health gate is `scripts/health-check.mjs`. On constrained machines, cap Cargo parallelism to avoid linker memory pressure:

```bash
CARGO_BUILD_JOBS=4 node scripts/health-check.mjs
```

For a clean worktree, install the locked dependencies first with `CI=true pnpm install --frozen-lockfile`. See [AGENTS.md](AGENTS.md) for the current gate commands and [the documentation index](docs/INDEX.md) for the docs map.

## Architecture and documentation

MiControl uses a React/TypeScript frontend, a Rust/Tauri backend, and separate Windows services for privileged bridge operations and embedded-controller access. See [architecture](docs/architecture.md), [release process](docs/release.md), and [crash reporting](docs/crash-reporting.md).

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). Licensed under [MIT](LICENSE).
