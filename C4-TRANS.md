# C4-TRANS

- Migrated six transcription helpers to `HardwareResult` without changing their behavior; retained `find_binary`'s existing `String` result and adapted it at the transcription boundary.
- Updated transcription command callers to propagate `HardwareError` and preserve install-task error mapping.
- Gates: `cargo check --lib --features face`, focused transcription tests (5 passed), Clippy with `-D warnings`, `cargo fmt --all -- --check`, and `git diff --check` passed.
