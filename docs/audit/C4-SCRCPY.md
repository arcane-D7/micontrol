# C4 H1: scrcpy_bridge

- Migradas as funções de erro do scrcpy para `HardwareResult`/`HardwareError`, sem alterar o comportamento.
- Atualizados os chamadores de `crossdevice` para aceitar erros tipados.
- Verificação: `cargo check --lib --features face`, testes focados (`3 passed`), Clippy com `-D warnings` e `cargo fmt --check` concluídos com sucesso.
- Nota de ambiente: o build-script avisou que o setup shell não existe no target partilhado e criou um placeholder temporário para validação de recursos.
