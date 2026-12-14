# C4 BRIDGEBIN

- Migradas as 8 ocorrências de `Result<_, String>` em `micontrol_bridge.rs` para `HardwareResult`.
- Mensagens de erro e JSON do pipe mantidos através da conversão explícita dos erros do bridge.
- Watchdog e protocolo não alterados.
- Verificação: `cargo check --lib --bins --features face`, `cargo clippy --bin micontrol_bridge --features face -- -D warnings` e `cargo fmt --check` passaram.
- Nota de ambiente: o build reportou a ausência do `micontrol_setup.exe` no target de integração e criou o placeholder temporário indicado pelo build script.
