# C4 Tail HW

## Resultado

Migracao parcial das funcoes `Result<_, String>` em `hw/` para `HardwareResult`/`HardwareError::Other`, mantendo os textos de erro. Convertidos os helpers em `display.rs`, `iot_events.rs`, `kde_connect.rs`, `os_turbo.rs`, `startup_manager.rs`, `syncthing.rs`, `adapter_power.rs`, `ble_presence.rs`, `cleanup.rs` e `os_turbo_policy.rs`.

## Limites de escopo

Mantidas assinaturas `Result<_, String>` em APIs que atravessam bordos cuja alteracao era proibida neste slice: `kde_connect::send_ping` (commands), `syncthing::set_folder_paused` (commands), `scenario_rules::set_rules` (commands), `startup_manager::apply_elevated_toggle` (elevated/lib) e `ecram_service_mgmt::ensure_service_running` (elevated). Tambem permanecem helpers sob `cfg(test)` em `display.rs` e `os_turbo.rs`. `update.rs` nao tinha uma ocorrencia concreta de `Result<_, String>` no codigo consultado.

Nao alterados `commands/`, `lib.rs`, `elevated.rs`, `util/`, `bootstrap.rs`, `health_supervisor.rs`, `bin/` nem o catalogo. Nao foi executado `check-error-catalog.mjs --update`.

## Verificacao

- `cargo check --lib --features face`: passou.
- `cargo test --lib --features face`: passou, 1226 passaram, 22 ignorados.
- `cargo clippy --lib --features face -- -D warnings`: passou.
- `cargo fmt --check`: passou.

Todos os comandos Rust foram executados a partir de `src-tauri` com `CARGO_TARGET_DIR=C:/Projects/miPC/wt/integration/src-tauri/target` e `--features face` quando aplicavel.
