# C4-HW

## Antes

- `util/registry.rs` expunha sete operações com erros em `String`.
- `display.rs` convertia o erro do registo assumindo que era `String`.
- Os restantes módulos previstos para esta fase ainda não foram migrados.

## Depois

- As sete operações de `RegKeyGuard` usam `HardwareResult` e erros `HardwareError::Registry`, preservando mensagens existentes.
- O consumidor em `display.rs` converte o erro tipado para manter o erro de registo na fronteira existente.
- Esta é uma fatia parcial; `scrcpy_bridge.rs`, `transcription.rs`, `adapter_power.rs`, `color_calibration.rs`, `localsend.rs`, `commands/hotkeys.rs`, `commands/ai_logs.rs` e `commands/ai.rs` permanecem por migrar.

## Verificação

- `cargo fmt --all -- --check`: passou.
- `cargo check --lib --bins --features face`: passou.
- `cargo test --lib util::registry --features face`: 2 passaram, 0 falharam.
- `cargo clippy --all-targets --features face -- -D warnings`: passou.
- `git diff --check`: passou.
- `node scripts/check-no-em-dash.mjs`: não executou porque falta o pacote `typescript` neste worktree.
