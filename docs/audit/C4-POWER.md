# C4 H3: adapter_power e hotkeys

- Migrados `adapter_power` para `HardwareResult`, convertendo falhas do bridge e de parsing para `HardwareError::Other`.
- Migrados comandos de hotkeys para `ErrorResponse`, preservando o comportamento e sem alterar UAC.
- `cargo check --lib --bins --features face`, testes focados (11/11) e `cargo fmt --check` passaram.
- Clippy bloqueado por três alertas preexistentes `chunks_exact_to_as_chunks` em `hw/driver_prepare.rs` (2) e `hw/ec_log.rs` (1).
