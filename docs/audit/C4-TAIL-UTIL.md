# C4-TAIL-UTIL

- Migradas as oito ocorrências enumeradas em `firewall.rs` (2), `win_service.rs` (2), `xml.rs` (2), `ai_usage.rs` (1) e `win_handle.rs` (1) para `HardwareResult` / `HardwareError::Other`, mantendo os textos existentes.
- Ajustados os chamadores diretos de `check_daily_limit` e `start_service` para o novo tipo. Os testes que verificavam texto de erro agora usam `to_string()`.
- Validação: `cargo check --lib --features face`, `cargo test --lib --features face` (1226 passaram, 22 ignorados), `cargo clippy --lib --features face -- -D warnings` e `cargo fmt --check` passaram.
- Não foi executado `check-error-catalog.mjs --update`. O build avisou que falta `micontrol_setup.exe` no target partilhado e criou o placeholder temporário indicado; os gates pedidos passaram.
