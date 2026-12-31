# C4 cross-device error migration

Migrated the cross-device command API in `src-tauri/src/commands/crossdevice.rs` from `Result<T, String>` to `HardwareResult<T>`, with `HardwareError::Other` adapters for legacy string-returning operations. The source contained 32 such public command signatures, not the 30 stated in the task context; all 32 were converted. No `hw/*` modules were changed.

The transfer-expiry message now uses a period and keeps no U+2014 in source or runtime text. The Tauri command boundary needs an `Into<InvokeError>` conversion for `HardwareError`; the conversion uses the existing `From<HardwareError> for String` representation.

Verification passed: `cargo check --lib --features face`, `cargo check --bins --features face`, `cargo test --lib commands::crossdevice --features face` (0 matching tests; 1230 filtered), `cargo clippy --lib --features face -- -D warnings`, `cargo fmt -- --check`, and a direct source scan confirming no literal U+2014. The repository `node scripts/check-no-em-dash.mjs` gate could not start because the `typescript` package is missing from this worktree.
