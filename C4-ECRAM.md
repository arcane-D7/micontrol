# C4-ECRAM

## Resultado

`ecram_service.rs` foi migrado de `Result<T, String>` para `HardwareResult<T>` nos helpers ECRAM, protocolo EC, handlers de pipe/autorizacao e arranque do servico. Conversoes de erros textuais usam `HardwareError::Other` para manter o texto de origem disponivel no erro. O formato JSON de resposta continua no formato `ok/error` existente.

## Validacao

- `cargo check --bin ecram_service --features face`: passou.
- `cargo test --bin ecram_service --features face`: passou.
- `cargo clippy --bin ecram_service --features face -- -D warnings`: passou.
- `cargo fmt`: aplicado ao ficheiro do binario.
- `scripts/check-no-em-dash.mjs`: nao executou; o runtime Node nao encontrou a dependencia `typescript` no checkout.

O build emitiu o aviso preexistente de placeholder temporario para `micontrol_setup.exe`, mas os comandos Cargo terminaram sem erros.
