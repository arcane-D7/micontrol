# Persistência de brightness source e hardware profile

## Resultado

- O dispatcher elevado deixou de gravar `brightness_source.json`. Após um `set_brightness` bem-sucedido, devolve a fonte ativa e o processo da aplicação grava o ficheiro no seu próprio `%LOCALAPPDATA%\MiControl`.
- O dispatcher elevado executa a descoberta sem persistência. A aplicação descodifica o perfil devolvido, grava `hardware_profile.json` no seu `%APPDATA%\MiControl` e atualiza o perfil global local.
- O formato JSON existente foi mantido, incluindo os campos `source`, `reason`, `updated_at_ms` para brightness e o perfil completo com assinatura HMAC para hardware.
- Foram adicionados testes de persistência e leitura JSON em diretórios temporários, sem WMI nem rede.

## Decisão

A persistência do perfil é feita no comando da aplicação, em vez de passar caminhos de utilizador ao dispatcher. É a via menos invasiva: o protocolo de descoberta continua a devolver o mesmo perfil, não há dependência de argumentos com caminhos sensíveis, e a app passa a ser dona das gravações por-utilizador. No brightness, o dispatcher devolve a fonte efetivamente usada para que a app grave o valor correto no seu contexto.

## Verificação

- `cargo check --lib --features face`: passou.
- `cargo test --lib hw::display --features face`: 62 passaram, 1 ignorado.
- `cargo test --lib hw::discovery --features face`: 12 passaram.
- `cargo clippy --lib --features face -- -D warnings`: passou.
- `cargo fmt --check`: passou.
- `git diff --check`: passou.

Os comandos Cargo usaram `CARGO_TARGET_DIR=C:/Projects/miPC/wt/integration/src-tauri/target`. O build script avisou que não encontrou `micontrol_setup.exe` e criou um placeholder temporário para validação de recursos. Não foi executado build, deploy nem acesso a hardware.
