# C4: elevated.rs, HardwareResult

- Antes: 12 firmas retornavam `Result<_, String>`.
- Depois: helpers de serviço, atualizador, recuperação do serviço Face e seleção de comandos usam `HardwareResult<_>`; erros locais de texto foram convertidos para `HardwareError`.
- Comportamento e protocolo de elevação mantidos.
- Verificação: `cargo check --lib --bins --features face`, `cargo clippy --lib --features face -- -D warnings`, `cargo fmt --check` e testes filtrados `elevated` passaram. Testes: 30 passaram, 0 falharam.
