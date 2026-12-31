# C4-TAIL-ELEV

- Migrado `src-tauri/src/elev_bridge.rs` de 14 para 0 ocorrências `Result<_, String>` (contagem no base `d791a60` e na árvore final).
- As funções de elevação, self-heal dos serviços, helpers UAC, registo de resultados e aviso de sweep usam `HardwareResult`/`HardwareError`. As mensagens existentes são preservadas em `HardwareError::Other` através da conversão já definida no crate.
- Atualizados os consumidores necessários: `commands/face.rs`, `commands/system.rs`, `health_supervisor.rs`, `hw/adapter_power.rs`, `hw/os_turbo.rs` e `hw/scenario_rules.rs`. Erros agora tipados são convertidos para texto apenas nos locais que guardam/formatam uma mensagem.
- Pesquisa de strings em `src-tauri/src` e `src-tauri/tests`: não foram encontrados testes que dependam das mensagens específicas migradas. Os testes `elev_bridge` relevantes passaram.
- Gates: `cargo check --lib --features face` passou; `cargo test --lib --features face` passou (1226 passaram, 22 ignorados); `cargo clippy --lib --features face -- -D warnings` passou; `cargo fmt --check` passou.
- Não foi executado `node scripts/check-error-catalog.mjs --update`. Sem build, push ou deploy.
- Nota de ambiente: o build script avisou que não encontrou `micontrol_setup.exe` no target partilhado e criou o placeholder temporário previsto para validação de recursos.
