# Persistência de eye protection e fan no contexto da app

## Resultado

A persistência per-user passou a ser feita pelo processo da app, depois de o dispatcher elevado confirmar sucesso. O helper elevado já não escreve no state store de eye protection nem no de fan. Os setters elevados não leem esses stores, pelo que não foi necessário passar valores adicionais por argumentos.

- Eye protection: o elevado aplica a gamma ramp sem persistir. O comando da app guarda `enabled` e `intensity` no `eye_protection_store()`, preservando o default 50, o clamp de 0 a 100 e o envelope JSON com `schema: 1`.
- Fan: o setter elevado continua a persistir o modo no registo HKLM e aplica as alterações de hardware. Depois de uma resposta bem-sucedida, o comando da app grava o snapshot last-known-good no `fan_store()`. O perfil continua a ser derivado pelas mesmas regras e a estrutura JSON mantém `schema: 1`, `profile`, `updated_at_ms`, `last_mode_code` e `last_speed_percent`.
- Leituras de fallback existentes continuam no processo da app. Os testes usam stores sob diretórios temporários e não invocam WMI.

## Verificação

Executado a partir de `src-tauri/`, com `CARGO_TARGET_DIR=C:/Projects/miPC/wt/integration/src-tauri/target` e `--features face`:

- `cargo check --lib --features face`: passou.
- `cargo test --lib hw::eye_protection --features face`: 5 passaram, 0 falharam.
- `cargo test --lib hw::fan --features face`: 21 passaram, 0 falharam.
- `cargo clippy --lib --features face -- -D warnings`: passou.
- `cargo fmt --check`: passou.
- `git diff --check`: passou.

O build mostrou o aviso preexistente de que `micontrol_setup.exe` não existe no target partilhado e foi criado um placeholder temporário para validação de recursos. Não foi feito build de distribuição, deploy, merge, push, nem acesso a hardware.

## Ficheiros alterados

- `src-tauri/src/commands/system.rs`
- `src-tauri/src/elevated.rs`
- `src-tauri/src/hw/eye_protection.rs`
- `src-tauri/src/hw/fan.rs`
- `PERSIST-EYE-FAN.md`
