# Brief: porta Linux minima do MiControl

Objetivo: construir a primeira camada Linux, suficiente para testar em hardware real os modos de
desempenho, as ventoinhas, as temperaturas e a bateria. Nao e uma porta da app. E a prova de que
o hardware responde em Linux sem driver assinado.

## Regras

- Nao alterar nada em `src-tauri/`. A porta Windows fica intacta.
- Nao criar PR, nao fazer merge para `main`. Commit e push apenas para `hermes/linux-minimal`.
- Sem `unsafe`. Sem daemons. Um binario CLI.
- Ler sysfs nao precisa de root. Escrever precisa, e o programa apenas reporta `permission denied`
  sem tentar elevar.
- Sem telemetria, sem rede, sem dependencias pesadas. Apenas `serde`, `serde_json` e `clap`.
- PT-PT ou ingles no codigo, o que for consistente. Sem travessao U+2014, sem emojis.

## Estrutura

```
linux/
  Cargo.toml                 workspace
  crates/micontrol-linux/
    Cargo.toml
    src/main.rs              CLI
    src/lib.rs
    src/sysfs.rs             descoberta e leitura de sysfs, com raiz configuravel
    src/profile.rs           platform_profile
    src/hwmon.rs             ventoinhas e temperaturas
    src/battery.rs           bateria e limite de carga
    src/report.rs            JSON agregado
    tests/cli.rs             testes contra fixtures
  tests/fixtures/sysfs/      arvore falsa de sysfs
  README.md
```

## Interfaces reais

| Funcao | Caminho |
|---|---|
| Perfil atual | `/sys/firmware/acpi/platform_profile` |
| Perfis disponiveis | `/sys/firmware/acpi/platform_profile_choices` |
| Sensores | `/sys/class/hwmon/hwmon*/` com `name`, `fan*_input`, `fan*_label`, `temp*_input`, `temp*_label` |
| Bateria | `/sys/class/power_supply/BAT*/` com `capacity`, `status`, `energy_now`, `power_now` |
| Limite de carga | `/sys/class/power_supply/BAT*/charge_control_end_threshold` (pode nao existir) |
| LED do teclado | `/sys/class/leds/*/brightness` |

A raiz de sysfs tem de ser configuravel pela variavel `MICONTROL_SYSFS_ROOT`, por omissao `/`.
Isso permite testar sem hardware.

## CLI

```
micontrol-linux probe                 # JSON com tudo
micontrol-linux profile               # perfil atual e escolhas
micontrol-linux profile set <nome>    # escreve, se permitido
micontrol-linux fans                  # RPM por ventoinha
micontrol-linux temps                 # temperaturas
micontrol-linux battery               # capacidade, estado, limite
micontrol-linux battery limit <pct>   # escreve, se existir o atributo
```

Todos os comandos escrevem JSON valido em stdout. Erros vao para stderr com codigo de saida
diferente de zero.

## Esquema JSON do `probe`

```json
{
  "generated_at": "2026-12-14T18:00:00Z",
  "profile": {"current": "balanced", "choices": ["low-power", "balanced", "performance"]},
  "fans": [{"name": "cpu", "label": "CPU", "rpm": 2400}],
  "temps": [{"name": "acpitz", "label": "temp1", "celsius": 45.0}],
  "battery": {
    "present": true,
    "capacity_percent": 80,
    "status": "Discharging",
    "charge_limit_percent": 80,
    "charge_limit_writable": true
  },
  "leds": [{"name": "platform::kbd_backlight", "brightness": 1, "max": 3}]
}
```

Campos ausentes ficam `null`. Nunca inventar valores.

## Tarefas, por ordem

1. `linux/` workspace e crate a compilar vazia.
2. `sysfs.rs` com raiz configuravel e leitura tolerante a ficheiros ausentes.
3. `profile` ler e escrever, com erro claro quando nao ha suporte.
4. `hwmon` descobrir ventoinhas e temperaturas, ordenar por nome.
5. `battery` ler capacidade, estado e limite; escrever limite so se o atributo existir.
6. `probe` agregar tudo no esquema acima.
7. Fixtures de sysfs e testes de CLI para os casos: tudo presente, sem bateria, sem hwmon,
   limite nao escrevivel.
8. `README.md` com exemplos reais e o que fazer se o `bitland-mifs-wmi` nao aparecer.

## Gates, em cada tarefa

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

## Condicao de paragem

Quando as oito tarefas estiverem feitas e os gates verdes, escrever `linux/DONE` com a data e o
resumo do que foi validado. Nao continuar a inventar trabalho.

Se o `bitland-mifs-wmi` nao estiver disponivel no kernel da VM, isso e esperado: a VM nao tem o
hardware. O codigo e os testes com fixtures continuam a ser o entregavel.
