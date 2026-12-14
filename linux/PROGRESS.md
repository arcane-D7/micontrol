# Linux Port Progress

Updated: 2026-12-14
Branch: `hermes/linux-minimal`

## Summary

- Closed: 2 of 8 tasks
- Blocked: 0 of 8 tasks
- Next: implement platform profile read and write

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

Status: pending

### 4. Hwmon fans and temperatures

Status: pending

### 5. Battery and charge limit

Status: pending

### 6. Aggregate probe report

Status: pending

### 7. Sysfs fixtures and CLI tests

Status: pending

### 8. README and driver troubleshooting

Status: pending
