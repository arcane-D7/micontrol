# C4-MISC

- `color_calibration.rs`: as found, its five public hardware operations already use `HardwareResult`; no further code change was needed.
- `localsend.rs`: migrated its HTTP client, file metadata, send and receiver-start errors to `HardwareResult`; updated command callers.
- `ai_logs.rs`: migrated log-path helpers and Tauri commands to `HardwareResult` without changing log behavior.
- Verification: `cargo check --lib --bins --features face`, LocalSend tests (21 passed), color calibration tests (12 passed), ai_logs filter (0 tests matched), `cargo clippy --all-targets --features face -- -D warnings`, and `cargo fmt --all -- --check` passed.
- Note: the build script emitted its existing missing setup-shell placeholder warning.
