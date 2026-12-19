# Persistência do limite de carga

## Causa

`set_charging_threshold` era executado pelo dispatcher elevado, cujo serviço corre como `LocalSystem`. A função persistia o limite em `%LOCALAPPDATA%\MiControl\state\charging.json`; nesse contexto, a localização pertencia ao perfil SYSTEM, não ao utilizador. A aplicação continuava a ler o estado do utilizador, pelo que o limite antigo podia reaparecer e ser reaplicado pelo reconciliador. `set_battery_care` também lia o limite pedido no contexto elevado.

## Correcção

- A escrita do limite foi removida de `hw::charging::set_charging_threshold`.
- A aplicação persiste o resultado de `set_charging_threshold` apenas depois do sucesso elevado, através de `persist_requested_threshold`.
- O comando `set_battery_care` envia explicitamente o limite actual, ou 100 ao desactivar. Depois do sucesso, a aplicação persiste o alvo calculado, incluindo o fallback de 80 quando se activa com um limite inválido ou 100.
- O dispatcher elevado usa agora o limite recebido nos argumentos e já não consulta o estado pedido.
- No caminho de leitura elevado, a aplicação substitui `requested_threshold` pelo valor do seu próprio state store e recalcula `applied` com esse valor.
- O reconciliador continua a enviar o limite vindo do estado lido na aplicação; não volta a persistir no elevado. A migração legada HKLM permanece como fallback de leitura.

## Testes

Executados a partir de `src-tauri` com `CARGO_TARGET_DIR=C:/Projects/miPC/wt/integration/src-tauri/target` e `--features face`:

- `cargo check --lib --features face`: passou.
- `cargo test --lib hw::charging --features face`: 35 passaram, 0 falharam, 1 ignorado por exigir hardware real.
- `cargo test --lib commands::hardware --features face`: 3 passaram, 0 falharam.
- `cargo clippy --lib --features face -- -D warnings`: passou.
- `cargo fmt --check`: passou.

Os testes novos confirmam a persistência e leitura pelo store isolado em diretório temporário e os alvos de bateria cuidada: desactivar resulta em 100; activar a 80 resulta em 80. Não foram executados testes de hardware real, builds, deploys nem operações de merge/push.
