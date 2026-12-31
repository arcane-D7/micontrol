# C4 Tail Core

- Migradas as 12 ocorrências indicadas para `HardwareResult`/`HardwareError`, usando `HardwareError::Other` para preservar as mensagens existentes.
- As commands Tauri continuam a entregar erro como string no campo `error`: mantida a conversão existente `HardwareError` para `InvokeError`, que serializa a resposta de erro como string.
- `check-error-catalog.mjs`: passou; a contagem baixou de 53 para 41 ocorrências legadas allowlisted.
- Gates passados com `--features face` e o target partilhado indicado:
  - `cargo fmt --all -- --check`
  - `cargo check --lib --bins --features face`
  - `cargo test --lib --features face`: 1226 passaram, 22 ignorados, 0 falharam.
  - `cargo clippy --lib --bins --features face -- -D warnings`
- O build script emitiu o aviso conhecido de placeholder temporário para `micontrol_setup.exe`, ausente no target partilhado. Não foi executado build, deploy, merge ou push.
