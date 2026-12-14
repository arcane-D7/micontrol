# Linux Port Progress

Updated: 2026-12-14
Branch: `hermes/linux-minimal`

## Summary

- Closed: 8 of 8 tasks
- Blocked: 0 of 8 tasks
- Next: write `linux/DONE`, rerun final gates, commit, and verify the remote branch

## Task log

### 1. Workspace and empty crate

Status: complete

Created the `linux/` Cargo workspace and `micontrol-linux` crate with the permitted dependencies (`serde`, `serde_json`, and `clap`). Added an empty library and CLI entry point, both forbidding unsafe code. Added a local target-directory ignore rule so build artifacts stay out of version control.

Gates: `cargo fmt --check` passed; `cargo clippy --all-targets -- -D warnings` passed; `cargo test` passed with 0 passed, 0 failed, and 0 ignored; `cargo build --release` passed. Verified by gate runner `lab-micontrol-t01-r2` on 2026-12-14.

### 2. Configurable sysfs root and tolerant reads

Status: complete

Added `Sysfs` root injection, `MICONTROL_SYSFS_ROOT` resolution with `/` as the default, absolute sysfs path mapping beneath the configured root, and trimmed reads that treat missing files as absent while propagating other I/O errors. Unit tests use isolated temporary fixture roots, not `/sys`.

Gates: `cargo fmt --check` passed; `cargo clippy --all-targets -- -D warnings` passed; `cargo test` passed with 3 passed, 0 failed, and 0 ignored; `cargo build --release` passed. Verified by gate runner `lab-micontrol-t02-r2` on 2026-12-14.

### 3. Platform profile read and write

Status: complete

Added profile and choices reads from the ACPI sysfs attributes, validation against kernel-provided choices, safe writes without privilege escalation, and JSON CLI output for `profile` and `profile set <name>`. Missing profile support returns a clear error; permission errors are reported without attempting elevation.

Gates: `cargo fmt --check` passed; `cargo clippy --all-targets -- -D warnings` passed; `cargo test` passed with 6 passed, 0 failed, and 0 ignored; `cargo build --release` passed. Verified by gate runner `lab-micontrol-t03` on 2026-12-14.

### 4. Hwmon fans and temperatures

Status: complete

Added hwmon discovery, fan RPM reads, temperature conversion from millidegrees Celsius, optional labels, stable name-based ordering, and JSON CLI commands `fans` and `temps`. A missing hwmon root returns empty sensor lists; tests use synthetic sysfs trees.

Gates: `cargo fmt --check` passed; `cargo clippy --all-targets -- -D warnings` passed; `cargo test` passed with 8 passed, 0 failed, and 0 ignored; `cargo build --release` passed. Verified by gate runner `lab-micontrol-t04` on 2026-12-14.

### 5. Battery and charge limit

Status: complete

Added battery discovery and reporting for presence, capacity, status, charge threshold, and current-process writability. Charge-limit writes validate the percentage and require the sysfs attribute to exist; permission errors are reported without privilege escalation. Added the `battery` and `battery limit <percent>` JSON CLI commands.

Gates: `cargo fmt --check` passed; `cargo clippy --all-targets -- -D warnings` passed; `cargo test` passed with 11 passed, 0 failed, and 0 ignored; `cargo build --release` passed. Verified by gate runner `lab-micontrol-t05` on 2026-12-14.

### 6. Aggregate probe report

Status: complete

Added the aggregate `probe` JSON report with UTC RFC 3339 generation time, optional profile fields, fans, temperatures, battery, and sorted keyboard LED readings. Unsupported or absent sensor values serialize as `null` or empty arrays without probing the real `/sys` tree in tests.

Gates: `cargo fmt --check` passed; `cargo clippy --all-targets -- -D warnings` passed; `cargo test` passed with 14 passed, 0 failed, and 0 ignored; `cargo build --release` passed. Verified by gate runner `lab-micontrol-t06` on 2026-12-14.

### 7. Sysfs fixtures and CLI tests

Status: complete

Added checked-in sysfs fixtures for all-present hardware, no battery, no hwmon, and a charge-limit attribute copied read-only during the test. CLI integration tests exercise `probe`, `profile`, fans, temperatures, battery reads, successful profile and battery writes, missing fields, and permission-denied handling. Every test passes an explicit `MICONTROL_SYSFS_ROOT` fixture path.

Gates: `cargo fmt --check` passed; `cargo clippy --all-targets -- -D warnings` passed; `cargo test` passed with 21 passed, 0 failed, and 0 ignored; `cargo build --release` passed. Verified by gate runner `lab-micontrol-t07` on 2026-12-14.

### 8. README and driver troubleshooting

Status: complete

Added `linux/README.md` with build and validation commands, CLI examples, the sysfs-root fixture workflow, write-permission behavior, a captured fixture report, and troubleshooting steps for `bitland-mifs-wmi`, the WMI GUIDs, and missing sysfs attributes. Documented that ERAM and EC Log are out of scope.

Gates: `cargo fmt --check` passed; `cargo clippy --all-targets -- -D warnings` passed; `cargo test` passed with 21 passed, 0 failed, and 0 ignored; `cargo build --release` passed. Verified by gate runner `lab-micontrol-t08` on 2026-12-14.
