# NPU Sysman Rust

## Implementação

- Adicionado `src-tauri/src/hw/npu_sysman.rs` com carga dinâmica de `C:\Windows\System32\ze_loader.dll` via `libloading`; não foi adicionada dependência.
- Expostos `get_npu_sysman` e os modelos serializáveis com lista de domínios de frequência, actual/request/TDP/efficient em MHz, throttleReasons, energia em microjoules, timestamp em microsegundos e potência média derivada.
- A potência só é preenchida depois de duas leituras válidas e quando energia e tempo são monotónicos e o delta temporal é positivo. O primeiro valor, rollover, timestamp repetido e falhas ficam sem potência (`None`). Valores de frequência negativos e não finitos são tratados como desconhecidos.
- Falta de DLL/símbolos, erro de inicialização/enumeração ou getter sem sucesso degrada para `unknown`/`None`. Temperatura permanece `None`; a contagem de sensores só é preenchida se a enumeração Sysman tiver sucesso.
- Chamadas implementadas são exclusivamente de leitura. Nenhum UAC, driver, ETW ou escrita no device foi usado.

## Layouts verificados

Consulta da especificação pública Level Zero Sysman: [frequency v1.9.0](https://oneapi-src.github.io/level-zero-spec/level-zero/1.9.0/sysman/api.html) e [frequency v1.22.20](https://oneapi-src.github.io/level-zero-spec/level-zero/latest/sysman/api/apis/frequency.html), mais [power v1.22.20](https://oneapi-src.github.io/level-zero-spec/level-zero/latest/sysman/api/apis/power.html). A estrutura `zes_freq_state_t` tem `stype`, `pNext`, cinco `double` (currentVoltage, request, tdp, efficient, actual) e `throttleReasons`; em x64 os offsets usados são 0, 8, 16, 24, 32, 40, 48, 56, tamanho 64. `zes_power_energy_counter_t` contém apenas dois `uint64_t`, energy e timestamp, offsets 0 e 8, tamanho 16. Testes unitários verificam estes tamanhos e offsets.

A documentação v1.9.0 confirma a mesma sequência de membros da estrutura de frequência. Não foi encontrada uma versão pública Level Zero Sysman v1.29 nesta verificação; a documentação atual consultada é v1.22.20.

## Verificação

- `cargo check --lib --features face`: passou.
- `cargo test --lib hw::npu_util --features face`: 5 passaram, incluindo a prova viva anterior de utilização PDH.
- `cargo test --lib hw::npu_sysman --features face`: 3 passaram, sem dependência de hardware.
- `cargo clippy --lib --features face -- -D warnings`: passou.
- `cargo fmt --check`: passou.
- Todos os comandos Cargo foram executados em `src-tauri` com `CARGO_TARGET_DIR=C:/Projects/miPC/wt/integration/src-tauri/target`. O hook `build.rs` emitiu o aviso de placeholder temporário para `micontrol_setup.exe`, conforme o próprio aviso; não foi executado `cargo build`.

Não foi feito teste Rust ao vivo do novo leitor Sysman nesta execução. Os valores de hardware registrados em `NPU-SYSMAN-FINDINGS.md` são da prova prévia, não desta integração Rust. O leitor escolhe o primeiro driver/device enumerado e ainda não filtra por PCI ID; os valores observados no relatório prévio identificaram um único device `8086:B03E` neste PC.
