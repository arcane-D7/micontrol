# C4-ICC

## Antes

- `icc_catalog.rs` tinha 10 ocorrências de resultados de erro baseados em `String`, incluindo a cache do catálogo.
- `color_calibration.rs` tinha 5 ocorrências por migrar, conforme o âmbito inicialmente previsto para a fase 2.

## Depois

- As 10 ocorrências em `icc_catalog.rs` usam `HardwareResult` e `HardwareError::Other`.
- Os consumidores ajustados nesta fase são `elevated.rs`, `commands/system.rs` e os testes do catálogo.
- `color_calibration.rs` ficou inalterado nesta fase.
- Comportamento de download e validação preservado.

## Verificação

- `cargo check --lib --features face`: passou.
- Testes `hw::icc_catalog`: 18 passaram, 0 falharam, 1 ignorado por depender da rede.
- Testes `hw::color_calibration`: 15 passaram, 0 falharam, 1 ignorado por alterar o perfil ICC ativo.
- `cargo clippy --lib --features face -- -D warnings`: passou.
- `cargo fmt --all -- --check`: passou.
- `check-no-em-dash`: passou. Foi executado com a dependência TypeScript do worktree de integração, pois este worktree não tem essa dependência instalada.

## Pendente

- Migrar os erros restantes em `color_calibration.rs` na fase 2.
