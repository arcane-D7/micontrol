# MiControl Linux

`micontrol-linux` is a small Linux command-line probe for MiControl hardware. It reads kernel-exported sysfs attributes and can request platform-profile or battery charge-limit changes. It is not a port of the Windows desktop application.

The first target is the Xiaomi TM2424 with Panther Lake. The Linux driver of interest is `bitland-mifs-wmi`, which exposes platform profiles, hwmon sensors, and keyboard LEDs when the kernel and hardware support them.

## Build and validate

From the repository root:

```sh
cd linux
cargo build --release
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The executable is `linux/target/release/micontrol-linux`. Runtime operation has no network access, telemetry, or daemon. The only direct dependencies are `clap`, `serde`, and `serde_json`.

## Commands

Every successful command writes JSON to stdout. Errors go to stderr and return a non-zero exit status.

```sh
./target/release/micontrol-linux probe
./target/release/micontrol-linux profile
./target/release/micontrol-linux profile set balanced
./target/release/micontrol-linux fans
./target/release/micontrol-linux temps
./target/release/micontrol-linux battery
./target/release/micontrol-linux battery limit 80
```

`probe` aggregates profile, fan, temperature, battery, and LED readings. `fans` and `temps` return arrays, including empty arrays when hwmon is unavailable. The battery charge limit is written only when `charge_control_end_threshold` exists. The requested percentage must be between 0 and 100. Profile writes are restricted to values listed by the kernel in `platform_profile_choices`.

## Sysfs root and fixtures

By default, the tool reads from `/`, which maps the interfaces to `/sys`. Set `MICONTROL_SYSFS_ROOT` to a fixture root for tests or diagnostics. For example, from this directory:

```sh
MICONTROL_SYSFS_ROOT=tests/fixtures/sysfs/all-present \
  ./target/release/micontrol-linux probe
```

The checked-in fixtures cover the all-present case, no battery, no hwmon, and a charge-limit attribute made read-only by the integration test. Tests set `MICONTROL_SYSFS_ROOT` explicitly and never access the host's real `/sys` tree.

Missing values are represented as JSON `null`; unavailable sensor collections are empty arrays. The probe's `generated_at` timestamp is UTC in RFC 3339 form. One captured output from the all-present fixture is:

```json
{
  "battery": {
    "capacity_percent": 80,
    "charge_limit_percent": 80,
    "charge_limit_writable": true,
    "present": true,
    "status": "Discharging"
  },
  "fans": [
    { "label": "CPU", "name": "cpu", "rpm": 2400 }
  ],
  "generated_at": "2026-12-14T22:50:35Z",
  "leds": [
    { "brightness": 2, "max": 3, "name": "platform::kbd_backlight" }
  ],
  "profile": {
    "choices": ["low-power", "balanced", "performance"],
    "current": "balanced"
  },
  "temps": [
    { "celsius": 45.0, "label": "temp1", "name": "cpu" }
  ]
}
```

The timestamp changes on each run. Sensor values are read from sysfs and are not synthesized by the tool.

## Permissions and safe writes

Reading the sysfs interfaces normally does not require root. Writing may be restricted by the kernel's file permissions. The CLI does not invoke `sudo`, change permissions, or attempt privilege escalation. If a write is denied, it reports the permission error and exits. Configure any required access outside this program according to the host's security policy.

## If the driver or attributes are missing

The VM used for development has no target laptop hardware, so missing hardware interfaces there are expected. Fixture-based tests remain the validation path for that environment.

On the target laptop:

1. Check whether the installed kernel provides the driver. If `modinfo` is available, run `modinfo bitland-mifs-wmi`. Treat a missing-module result as a clue about the current kernel package, not conclusive proof that the driver is absent, since support may be built into the kernel.
2. Check whether the ACPI platform-profile attributes exist:

   ```sh
   ls -l /sys/firmware/acpi/platform_profile \
     /sys/firmware/acpi/platform_profile_choices
   ```

3. Check hwmon sensors, battery interfaces, and LEDs:

   ```sh
   ls -l /sys/class/hwmon
   ls -l /sys/class/power_supply
   ls -l /sys/class/leds
   ```

4. If the driver is available but the expected attributes do not appear, inspect the current kernel log for WMI, MIFS, ACPI, or probe errors, then confirm that the kernel supports the laptop and firmware revision. The driver is associated with these WMI GUIDs:

   - `B60BFB48-3E5B-49E4-A0E9-8CFFE1B3434B`
   - `46C93E13-EE9B-4262-8488-563BCA757FEF`

5. Run `micontrol-linux probe` again after the expected sysfs attributes are present. A missing profile causes the `profile` command to return a clear unsupported error. Missing hwmon or LED entries produce empty arrays, and missing individual readings remain `null`.

ERAM access at `0xFE0B0300` and the EC Log are outside this Linux port.
