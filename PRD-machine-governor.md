# PRD: Governor da máquina no miControl

| Campo | Valor |
|---|---|
| Versão | 1.0 |
| Data | 2026-11-19 |
| Autor | Hermes Agent, para Marcos Freitas |
| Estado | Aprovado para implementação (decisões B1 a B5 fechadas) |
| Repo | `C:/Projects/miPC/miControl` |
| Documento anterior | `miPC/audit-20261119-machine-governor/PROPOSAL.md` |

---

## 1. Contrato de decisão

Estas cinco decisões estão fechadas pelo dono e não se reabrem durante a implementação.

| ID | Decisão | Efeito no produto |
|---|---|---|
| B1 | O governor corre no plano System, activado pelo miControl, e funciona com o app fechado. O app pode removê-lo. Vem desligado por omissão | Serviço `micontrol_bridge` ganha o módulo; toggle e remoção na UI; primeiro arranque não liga nada |
| B2 | Dev stack é um servidor de desenvolvimento (por exemplo `next dev`) que estoura o limite. Mata-se, com alerta explícito de possível fuga de memória, e o agente pode corrigir e relançar | Acção `kill_supervisor` + evento de alerta com árvore, taxa de crescimento e antepassado |
| B3 | Gateway do Hermes e portless entram como **watchdogs personalizados**: o utilizador ou o agente preenche um modelo do que observar, do que registar e do que fazer no limite. Adicionar exige elevação no momento de guardar | Modelo de watchdog + gate de elevação no save + validação de esquema |
| B4 | Retenção do ledger com três opções (7, 30, 90 dias) e 30 por omissão | Selector na UI, valor por omissão 30 |
| B5 | MCP só se audita. Gerar configuração de clientes é responsabilidade do utilizador. Centralizar é opcional e fica para depois | Módulo de auditoria e alerta, sem escrita de configs |
| B6 | **Tudo em Rust.** Nenhum módulo entra como Python, nem em produção nem como chamada a um interpretador | Os scripts que provaram o comportamento ficam como especificação até o equivalente Rust passar a aceitação; a árvore do miControl não ganha um único `.py` |

## 2. Problema

A 17/11 a máquina foi abaixo com `0x1A MEMORY_MANAGEMENT`. O que se mediu depois: um `node.exe` com 20,48 GiB de commit privado a crescer uns 70 MB por segundo, commit total nos 116,30 GB contra um limite de 136,95 GB, e um pagefile que o sistema esticou até 44 GB com pico de uso de 2,6 GB.

O miControl estava instalado e a funcionar. Não avisou, porque não podia:

| Lacuna no código | Ficheiro | Consequência |
|---|---|---|
| `ProcessInfo` tem `name`, `pid`, `cpu_percent`, `memory_mb` | `hw/processes.rs:17-24` | Working set em vez de commit: 20 GiB de commit podem parecer 2 GiB |
| Nenhuma leitura de commit, limite ou pagefile | todo o `src-tauri/src` | O número que matou a máquina é invisível |
| Nenhum parentesco nem linha de comando | `hw/processes.rs` | Não se sabe qual agente lançou o processo |
| `SystemInfo.ram_used_gb` | `hw/system_info.rs:345` | O painel mostra RAM, não pressão |
| Nenhuma noção de `MMAgent` ou `PageCombining` | todo o `src-tauri/src` | Compactação de memória gerida às cegas |

O que já existe e serve de fundação:

| Fundação | Ficheiro | Reutilização |
|---|---|---|
| Supervisor de saúde com recovery limitado | `health_supervisor.rs` (332 l.) | Modelo de estado e ciclo |
| Amostragem PDH por PID (CPU, GPU, NPU, rede) | `hw/taskmgr.rs` (840 l.) | Fonte de CPU e contadores |
| Motor de tweaks com risco e restore | `hw/sys_opt.rs` (1 249 l., 22 tweaks) | Onde entram os tweaks de sistema |
| Limpeza de disco segura para junctions | `hw/cleanup.rs` (440 l.) | Política de idades |
| Dispatcher privilegiado assinado | `elevated.rs` (3 189 l., 54 comandos) | Todos os comandos novos com elevação |
| Pipe assinado v3 | `elev_bridge.rs`, `bin/micontrol_bridge.rs` | Transporte do governor e dos eventos |

## 3. Âmbito

**Dentro:**

1. Amostra por processo com commit privado, pai, linha de comando, idade e janela visível.
2. Pressão da máquina (commit usado e limite, standby, páginas comprimidas, pico do pagefile).
3. Ciclo de governor no serviço, desligado por omissão, com política em ficheiro.
4. Trim de memória ociosa e modo de eficiência, sem matar.
5. Leash de dev stacks com kill do supervisor e alerta de fuga.
6. Watchdogs personalizados com gate de elevação no save.
7. Tweaks de sistema migrados para `sys_opt` com restore provado.
8. Auditoria da frota MCP, só leitura, com alerta.
9. Ledger de acções com retenção configurável e cadeia HMAC.
10. Auditoria de tarefas agendadas que abrem consola.

**Fora:**

1. Substituir o watchdog do Hermes. O miControl observa e alerta, não substitui.
2. Gerar ou corrigir configurações de clientes MCP (B5).
3. Executar comandos arbitrários a partir de um watchdog (ver secção 8).
4. Limpeza agressiva de disco sem aprovação. Mantém-se o comportamento actual de `cleanup.rs`.
5. Alterar perfis de energia. Isso é do `os_turbo`, não do governor.

## 4. Arquitectura

### 4.1 Onde vive o governor, e porque não é um serviço novo

O governor é um módulo do serviço `micontrol_bridge`, que já é LocalSystem, já arranca com o sistema, já tem o pipe assinado v3 endurecido pela correcção SEC-01 e já é reinstalado pelo hook de instalação.

| Critério | Serviço novo `MiControlGovernor` | Módulo no `micontrol_bridge` (escolhido) |
|---|---|---|
| Corre com o app fechado | Sim | Sim |
| Superfície de ataque nova | Um serviço SYSTEM e um pipe novos | Zero, reutiliza o pipe endurecido |
| Instalação e desinstalação | Segundo ciclo completo de serviço, com os problemas de ACL já conhecidos | Nenhum ciclo novo |
| Isolamento de falhas | Total | Thread própria com `catch_unwind` e supervisão pelo `health_supervisor` |
| Remoção pelo app | `sc delete` com elevação | Purga de política, ledger e desactivação |

O isolamento de falhas resolve-se com uma thread dedicada: um `panic` numa thread Rust não derruba o processo, e o `health_supervisor` já reinicia o que morre. A condição que justificaria um serviço separado é actualização independente do governor, que não está no âmbito.

### 4.2 Três planos

```
App Tauri (decide e mostra)          -- toggle, politica, revisao, purge
  |  pipe v3 / ficheiro v2, HMAC
micontrol_bridge (SYSTEM, sempre)    -- amostra, avalia, actua, escreve ledger
  |  comandos assinados
elevated.rs (HighestAvailable)       -- pagefile, servicos, HKLM, MMAgent, watchdogs
```

### 4.3 Ciclo

Um ciclo a cada 60 s (configurável 15 a 300 s), com orçamento próprio:

1. Ler política. Se o ficheiro mudou, recarregar e registar em evento.
2. Amostrar processos com PDH em cache e toolhelp para pai e linha de comando.
3. Calcular pressão da máquina.
4. Avaliar regras por ordem: protecções, dev stacks, watchdogs personalizados, trim.
5. Executar no máximo N acções por ciclo (por omissão 4), com cooldown por processo.
6. Escrever no ledger e publicar eventos.

O ciclo nunca bloqueia o atendimento do pipe: amostragem e acções correm em `spawn_blocking` com timeout, como manda a regra herdada do `micontrol-ops`.

### 4.4 Regra de linguagem: tudo em Rust, nada de Python

O miControl é uma aplicação Rust e não vai buscar um interpretador emprestado. As ferramentas que provaram o comportamento no terreno ficam como **especificação**, não como código a invocar em produção. Nenhum caminho do governor faz `subprocess` para Python, para PowerShell ou para `wscript`: cada comportamento é reimplementado com as APIs que o repo já usa, nomeadamente o crate `windows`, PDH, toolhelp32, `SetProcessInformation` e `EmptyWorkingSet`.

| Script actual | O que se preserva | Onde entra em Rust |
|---|---|---|
| `mem_guard.py` | commit privado, EcoQoS, `EmptyWorkingSet`, exclusão de janelas visíveis | `hw/processes.rs` + `hw/governor/memory.rs` |
| `dev_reaper.py` | kill do antepassado supervisor, órfão, ocioso | `hw/governor/devstacks.rs` |
| `mcp_registry.py` | declarado vs vivo vs órfão, por cliente | `hw/governor/mcp_fleet.rs` |
| `cmd_ledger.py` | cmdline, ppid, acção, motivo, rotação | `hw/governor/ledger.rs` |
| `disk_hygiene.py` | política por idade, junctions intocáveis | `hw/cleanup.rs` |
| `window_flash_watch.py` | acções de consola em tarefas agendadas | `hw/startup.rs` |
| Tweaks em PowerShell | valores actuais, apply e revert lido de volta | `hw/sys_opt.rs` + `elevated.rs` |

Regras da migração:

1. **Paridade antes de desligar.** O script original continua a correr até o equivalente Rust passar os critérios da fase. No commit que fecha a paridade, a tarefa agendada é desactivada e o script é arquivado **fora do repo**, em `miPC/audit-20261119-machine-governor/legacy/`.
2. **Teste que reproduz o caso medido.** Não basta compilar: cada migração traz um teste que reproduz o cenário real (processo sintético que cresce, stack a 70 MB/s, órfão de MCP, tarefa com acção de consola).
3. **Sem híbridos.** Nada de "Rust chama o script porque é mais rápido de escrever". Um módulo meio Rust meio Python é o pior dos dois mundos: dois ambientes, duas políticas de erro, duas formas de falhar em silêncio.
4. **Gate próprio.** `scripts/check-no-python.mjs` falha se encontrar `*.py`, `*.pyc` ou `__pycache__` na árvore do app, e entra no `health-check.mjs` e no CI na mesma PR.

Os scripts do Hermes (`mem_guard.py`, `dev_reaper.py`, `mcp_registry.py` e companhia) vivem em `%LOCALAPPDATA%\hermes\bin`, não na árvore do miControl, e são retirados fase a fase, quando o equivalente Rust estiver provado. Não são portados para o repo: são comportamento a copiar e ficheiro a apagar.

## 5. Modelo de dados

```rust
pub struct ProcessSample {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub cmdline: String,
    pub private_bytes: u64,      // commit privado
    pub working_set: u64,
    pub cpu_percent: f64,
    pub age_secs: u64,
    pub has_visible_window: bool,
    pub session_id: u32,
    pub ancestry: Vec<Ancestor>, // até 4 níveis, nome + pid + cmdline curta
}

pub struct MachinePressure {
    pub commit_used: u64,
    pub commit_limit: u64,
    pub standby_normal: u64,
    pub compressed_pages: u64,
    pub pagefile_peak: u64,
    pub free_disk_gb: f64,
}

pub struct Policy {
    pub version: u32,
    pub cycle_secs: u64,
    pub max_actions_per_cycle: u32,
    pub memory: MemoryPolicy,
    pub dev_stacks: DevStackPolicy,
    pub watchdogs: Vec<String>,      // ids, o conteúdo vive em ficheiro próprio
    pub ledger_retention_days: u32,  // 7, 30 ou 90
    pub dry_run: bool,
}
```

Ficheiros em `%PROGRAMDATA%\MiControl\governor\`:

| Ficheiro | Conteúdo | ACL |
|---|---|---|
| `policy.json` | Política activa | SYSTEM e Administrators escrevem, utilizador interactivo lê |
| `watchdogs\<id>.json` | Um watchdog personalizado | Igual |
| `ledger-YYYYMMDD.jsonl` | Acções e eventos, cadeia HMAC | Append por SYSTEM, leitura pelo utilizador |
| `state.json` | Última execução, cooldowns, contadores | SYSTEM |

A cadeia HMAC segue o padrão do `consent_audit.log` que já existe: cada linha inclui o HMAC da anterior, portanto apagar ou reordenar linhas detecta-se na leitura.

## 6. Contrato de comandos

### 6.1 Pipe v3, leitura

| Comando | Devolve |
|---|---|
| `governor_status` | `{enabled, dry_run, cycle_secs, last_cycle_at, actions_total, policy_version}` |
| `machine_snapshot` | `MachinePressure` + top 20 por commit privado |
| `process_sample` | `ProcessSample` de um pid |
| `governor_events` | Eventos desde um id, com paginação de 200 |
| `dev_stacks` | Lista com root pid, porta, url, commit, taxa de crescimento, estado |
| `custom_watchdog_list` | Lista com id, nome, autor, data, estado |
| `custom_watchdog_preview` | O que o watchdog faria nos últimos 7 dias, calculado sobre o ledger |
| `mcp_fleet_audit` | Declarado, vivo e órfão por cliente |

### 6.2 Pipe v3, escrita (sem elevação)

| Comando | Efeito |
|---|---|
| `governor_enable` | Liga ou desliga o ciclo. Exige `confirm: true` e devolve o estado lido |
| `dev_stack_close` | Fecha um dev stack pelo root pid, matando o supervisor |
| `governor_ledger_tail` | Últimas N linhas paginadas |

### 6.3 Elevado, assinado

Todos entram na whitelist do `elevated.rs`, com verificação de esquema e readback antes de reportar sucesso.

| Comando | Validação |
|---|---|
| `save_custom_watchdog` | Esquema completo, acções do conjunto fechado, autor obrigatório, recusa comandos |
| `delete_custom_watchdog` | Id existente, autoria registada |
| `governor_purge` | Confirmação explícita, apaga política, watchdogs e ledger, desliga o ciclo |
| `set_pagefile` | 4096 a 65536 MB, inteiros, readback obrigatório |
| `set_service_start` | Nome numa allowlist fechada, modo `disabled` ou `manual` |
| `set_wu_policy` | Liga ou desliga o conjunto de políticas e serviços |
| `set_mmagent` | `page_combining` booleano, readback por `Get-MMAgent` |

## 7. Requisitos funcionais

| ID | Requisito | Prioridade |
|---|---|---|
| RF-01 | Amostra por processo com commit privado, pai, linha de comando, idade, janela visível e antepassados até 4 níveis | Must |
| RF-02 | Pressão da máquina com commit usado e limite, standby, páginas comprimidas, pico do pagefile e disco livre | Must |
| RF-03 | Ciclo de governor no serviço, desligado por omissão, com política recarregável sem reiniciar | Must |
| RF-04 | Trim de memória e modo de eficiência só em processos sem janela visível, com idade mínima e CPU abaixo do limiar | Must |
| RF-05 | Lista `never` intocável e protecção de processos do próprio miControl, do Hermes e dos serviços críticos | Must |
| RF-06 | Leash de dev stacks: detectar, classificar (runaway, órfão, ocioso) e fechar matando o supervisor | Must |
| RF-07 | Alerta de fuga com pid, pai, linha de comando, pico, taxa de crescimento, duração e antepassado que lançou | Must |
| RF-08 | Watchdogs personalizados com modelo declarativo e gate de elevação no save | Must |
| RF-09 | Pré-visualização do que um watchdog faria, calculada sobre o histórico, antes de guardar | Must |
| RF-10 | Ledger com retenção 7, 30 ou 90 dias, 30 por omissão, com cadeia HMAC | Must |
| RF-11 | Auditoria de tarefas agendadas que abrem consola visível | Should |
| RF-12 | Auditoria da frota MCP com detecção de órfãos e alerta, sem escrever configs | Should |
| RF-13 | Tweaks de sistema migrados para `sys_opt` com restore provado: telemetria Intel, Windows Update, Edge, pagefile, PageCombining | Must |
| RF-14 | Modo de simulação: o governor avalia e regista sem actuar, ligado por omissão nas primeiras 24 h | Must |
| RF-15 | Botão de remoção que desliga o ciclo e apaga política, watchdogs e ledger | Must |
| RF-16 | Sugestão de activação quando a pressão passa de 85% em duas amostras, sem ligar sozinho | Should |
| RF-17 | Suporte a três locales novos em todas as strings, com paridade no gate de i18n | Must |
| RF-18 | Cada módulo migrado de Python tem paridade de comportamento provada por teste que reproduz o caso medido, e o script original é desligado no mesmo commit | Must |

## 8. Requisitos não funcionais e regras de segurança

| ID | Requisito |
|---|---|
| RNF-01 | `machine_snapshot` responde em menos de 300 ms com 400 processos |
| RNF-02 | Ciclo completo custa menos de 1,5% de um núcleo em média, medido no próprio bridge |
| RNF-03 | Nenhuma chamada síncrona dentro de contexto async. `spawn_blocking` com timeout em toda a IO |
| RNF-04 | Nenhuma acção sem linha no ledger. Ledger append-only com HMAC encadeado |
| RNF-05 | Zero execução de comandos arbitrários. As acções de um watchdog são um conjunto fechado: `log`, `alert`, `restart_process`, `kill_process`, `stop_service` |
| RNF-06 | Watchdog novo exige elevação no momento de guardar, sempre, mesmo para o dono |
| RNF-07 | O governor nunca toca em processo com janela visível, em sessão 0 protegida, nem nos nomes da lista `never` |
| RNF-08 | Toda a string passa por `t()`, os quatro locales espelham, `check-i18n` e `i18nParity` verdes |
| RNF-09 | Nenhum emoji na UI. Ícones do catálogo SVG |
| RNF-10 | Nenhum estado reportado como aplicado sem leitura de retorno |
| RNF-11 | Zero ficheiros Python na árvore do miControl: `check-no-python.mjs` no `health-check.mjs` e no CI |
| RNF-12 | Nenhum subprocesso para Python, PowerShell ou `wscript` em produção. A única excepção é o instalador |
| RNF-13 | Unidades verificadas: `TotalVirtualMemorySize` vem em KB, e todo o valor publicado é testado contra `Get-Counter` ou contra a fonte autoritativa |

### 8.1 Porque o gate de elevação no save resolve o problema certo

Um watchdog é, por natureza, um mecanismo que corre com privilégios elevados e age sobre processos. Se um utilizador sem privilégios pudesse escrever um, teria persistência. O gate de elevação no save garante três coisas ao mesmo tempo:

1. Quem cria um watchdog é quem tem o direito de elevar, e o UAC deixa esse facto registado.
2. O ficheiro nasce em `%PROGRAMDATA%` com ACL de escrita só para SYSTEM e Administrators, portanto depois do save nem o próprio utilizador o altera sem elevar de novo.
3. Cada save fica no ledger com autor, hora e o diff do que mudou.

A isto junta-se a regra RNF-05. Sem ela, o gate de elevação só protegeria a primeira escrita, e um watchdog com `run_command` seria exactamente a persistência que o gate evita.

### 8.2 Regras do dono que o F3 herda

Estas não se reabrem durante a implementação:

1. O Windows Update fica desligado de forma permanente, porque as actualizações quebraram drivers. A política `Drivers\ExcludeWUDriversInQualityUpdate=1` é a metade que protege o hardware se algo reactivar o serviço, e aplica-se sempre em conjunto com `AU\NoAutoUpdate=1`.
2. O pagefile nunca é desligado. Fixar o tamanho é permitido e desejado; remover a folga de commit transforma uma fuga num bugcheck.
3. Não se tocam `SysMain`, `WSearch`, Defender nem Spooler.
4. Nada de "limpa-RAM". A standby list é cache de ficheiros. Liberta-se memória com trim de working set ocioso ou corrigindo o processo que fura.
5. Serviços, pagefile e qualquer agente sempre-ligado aplicam-se só com aprovação explícita do dono naquela ronda, com o valor proposto, o valor actual e a linha de reversão escritos antes.

## 9. Alerta de fuga de memória

Quando um dev stack estoura o limite, a UI e o evento dizem a mesma coisa:

```
Limite de memória excedido
next dev (pid 12400, pai 30564) chegou a 6,29 GiB de commit.
Cresceu 70,2 MB/s durante 4 min. Limite configurado: 4 GiB.
Possível fuga de memória. O processo e o supervisor foram fechados.
Lançado por: hermes-agent > pnpm dev (portless) > next dev
Sugestão: corrigir a fuga e relançar. O ficheiro de log está em ...
```

Regras do alerta:

1. Nunca dizer "fuga confirmada". Dizer "possível fuga", porque pode ser carga legítima.
2. Incluir sempre a taxa de crescimento e a duração: é o que distingue carga de fuga.
3. Incluir o antepassado, para se saber qual agente relançar.
4. Entregar por três canais: cartão na app, notificação do Windows e evento `governor_events` para agentes.
5. Nunca repetir o alerta para o mesmo pid em menos de 30 min.

## 10. Fases

### F1. Observabilidade (2 a 3 dias)

Entrega: RF-01, RF-02, RF-03 (só leitura), RF-17 parcial, tab `taskmanager` com commit e pai, aviso de pressão no `overview`.

Aceitação:
1. `machine_snapshot` em menos de 300 ms com 400 processos.
2. `commit_limit` a 1% de `Get-Counter '\Memory\Commit Limit'`.
3. Zero acções: o ledger de F1 só tem leituras.

### F2. Governor de memória e dev stacks (4 a 5 dias)

Entrega: RF-04 a RF-07, RF-14, RF-15.

Aceitação:
1. Processo sintético com 2 GiB ociosos desce abaixo de 500 MB em dois ciclos, sem morrer.
2. Stack a crescer 70 MB/s é fechado em menos de 90 s após o limite, com o supervisor como pid morto no ledger.
3. `micontrol.exe`, `hermes.exe` e processos com janela visível nunca aparecem como tocados.
4. Sem respawn em 30 s.
5. Modo de simulação ligado nas primeiras 24 h e o utilizador vê a lista do que teria feito.
6. As tarefas `\Hermes\MemGuard`, `\Hermes\DevReaper` e `\Hermes\McpReaper` ficam desactivadas no mesmo commit que liga o governor, e os scripts Python correspondentes saem da árvore do Hermes.

### F3. Tweaks reversíveis (3 dias)

Entrega: RF-13 e os comandos elevados de `set_pagefile`, `set_service_start`, `set_wu_policy`, `set_mmagent`.

Aceitação:
1. Export de registo antes e depois de aplicar e restaurar dá diff vazio nos seis conjuntos.
2. `set_pagefile` recusa fora de 4096 a 65536 e reporta o valor lido.
3. `set_mmagent` confirma `PageCombining` por leitura.
4. Nenhuma das seis operações invoca PowerShell, `wscript` ou Python: são Rust a escrever registo e a ler de volta pela fonte autoritativa.
5. `check-no-python.mjs` verde sobre a árvore do app.

### F4. Watchdogs personalizados, MCP e tarefas (4 a 5 dias)

Entrega: RF-08 a RF-12.

Aceitação:
1. Guardar um watchdog sem elevação falha e não escreve ficheiro.
2. Um watchdog com `run_command` é recusado pelo esquema, com mensagem clara.
3. A pré-visualização acerta no número de disparos dos últimos 7 dias sobre um caso conhecido (`bench-guard`).
4. Órfão de MCP com pai morto é detectado em menos de 5 min e o alerta nomeia o cliente.
5. A auditoria de tarefas sinaliza a `bench-guard` original e deixa de sinalizar depois da correcção.

Total: 13 a 16 dias de trabalho efectivo, quatro entregas independentes.

## 11. Riscos

| Risco | Probabilidade | Impacto | Mitigação |
|---|---|---|---|
| Governor mata trabalho do dono | Média | Alto | Modo simulação 24 h, lista `never`, janela visível sagrada, ledger completo |
| Custo de amostragem em 400 processos | Baixa | Médio | PDH em cache, medir antes e depois, contador exposto na UI |
| Dois governadores a competir | Alta até F2 fechar | Médio | No commit que liga F2, as tarefas `MemGuard`, `DevReaper` e `McpReaper` são desactivadas |
| Watchdog vira persistência | Baixa com as regras | Alto | Elevação no save, conjunto fechado de acções, ACL de escrita, ledger |
| Panic no ciclo derruba o bridge | Baixa | Alto | Thread com `catch_unwind`, supervisão existente, teste de panic injectado |
| Duplicação com `os_turbo` | Média | Baixo | Fronteira escrita: governor é pressão de recursos, `os_turbo` é perfil de energia |
| Regressão de i18n | Média | Baixo | `check-i18n` e `i18nParity` no gate de 12 passos |
| Alguém propõe chamar o script Python "só para desbloquear" | Média | Alto | Decisão B6 é contrato: a migração fecha com paridade e teste, o script não entra como dependência em nenhuma fase |

## 12. Trabalho futuro, fora desta versão

1. Centralização e unificação de MCPs, se o dono pedir. Hoje só se audita.
2. Serviço separado `MiControlGovernor` se for preciso actualizar o governor sem tocar no bridge.
3. Correlação entre pressão de memória e latência de hardware. A investigação de 17/11 mostrou que a latência do WMI da bateria subiu de 1,9 s para 14,5 s antes do crash: o governor pode registar essa correlação e avisar mais cedo.
4. Exportação do ledger para um formato que o `wf-audit-machine` possa consumir.

## 13. Aceitação global

O PRD está cumprido quando, numa máquina com o governor ligado em modo real:

1. Um processo que cresce sem limite é fechado e o alerta nomeia a fuga e o antepassado.
2. A pressão de memória está visível na app em tempo real, incluindo commit e limite.
3. Um watchdog personalizado criado pelo dono dispara quando deve e nunca executa comandos.
4. Todos os tweaks de sistema aplicados pela app podem ser revertidos e o diff prova-o.
5. Remover o governor deixa a máquina exactamente como estava antes de ele existir.
6. A árvore do miControl não contém um único ficheiro Python, e o gate falha se alguém introduzir um.
---

## 14. Adenda de pré-implementação (2026-11-19)

Escrita depois da avaliação do PRD, de uma passagem de edge cases, de um log-check desde a última instalação (2026-11-18 20:39) e da auditoria full-app de 2026-11-18. Esta adenda **não reabre** B1-B6; acrescenta decisões novas (B7-B10), requisitos e a fase F0.

### 14.1 Correção ao pressuposto de segurança

O §4.1 afirma que o pipe do bridge "já tem o pipe assinado v3 endurecido pela correcção SEC-01". **Errado**: o SEC-01 endureceu o pipe `\\.\pipe\ecram_service` (DACL `SYSTEM+IU`, writes autenticados). O pipe `\\.\pipe\micontrol_bridge` continua com `D:(A;;GA;;;WD)` (SEC-06), sem anti-replay (SEC-07) e com `caller_pid` por validar (SEC-05). Como o governor acrescenta a esse pipe `kill_process`, `stop_service`, `set_pagefile` e `save_custom_watchdog`, o endurecimento do bridge passa a ser **pré-requisito de F1**, não trabalho paralelo.

### 14.2 Decisões novas

| ID | Decisão | Efeito |
|---|---|---|
| **B7** | Nenhuma função do miControl pode fazer piscar uma janela de consola. Todo o spawn usa `CREATE_NO_WINDOW` (0x08000000) através de um helper canónico, e um gate estático falha o build se aparecer um spawn sem guarda | `util/process_spawn.rs` como único ponto de spawn; `check-windowless-spawns.mjs` no health-check e no CI |
| **B8** | Antes de F1, as duplicações de helpers (spawn, schtasks, PowerShell, registo, WMI, JSON de estado, timeouts) são unificadas; cada categoria tem um dono único | Trabalho de F0.5, sem mudança de comportamento visível |
| **B9** | A chave HMAC do ledger vive em `%PROGRAMDATA%\MiControl\governor\ledger.key`, gerada no primeiro arranque pelo bridge, ACL `SYSTEM` (full) e `Administrators` (read); rotação manual documentada; ausência da chave = ledger em modo "sem cadeia" com aviso, nunca falha do ciclo | RNF-15 |
| **B10** | O governor tem auto-protecção: orçamento de tempo e memória por ciclo, e o ciclo degrada para leitura quando o ledger não pode ser escrito (disco cheio, ACL) | RNF-16, RNF-17 |

### 14.3 Requisitos novos

| ID | Requisito | Prioridade |
|---|---|---|
| RF-19 | Zero janelas de consola: todo o spawn de produção passa pelo helper com `CREATE_NO_WINDOW`, incluindo os 24 sítios hoje sem guarda (`scrcpy_bridge`, `transcription`, `privacy`, `sys_opt`, `micontrol_face_svc`, `crash_recovery`, `debug_log`, `ai_logs`, `face`, `icc_catalog`, entre outros) | Must |
| RF-20 | Auto-protecção do ciclo: orçamento de 60 s por ciclo com abort limpo, memória do bridge monitorizada, e o governor nunca se mata a si nem ao bridge | Must |
| RF-21 | Degradação do ledger: escrita falhada não interrompe o ciclo; o evento é marcado `ledger_degraded` e a UI mostra o aviso | Must |
| RF-22 | `caller_pid` validado no pipe do bridge (processo existente, mesma sessão, não reutilizado desde a assinatura) | Must (F0) |

| ID | Requisito não funcional |
|---|---|
| RNF-14 | `check-windowless-spawns.mjs` verde: zero `Command::new` sem `CREATE_NO_WINDOW` em `src-tauri/src` fora de testes |
| RNF-15 | Chave HMAC do ledger com ACL restrita e rotação documentada; a cadeia detecta remoção/reordenação |
| RNF-16 | Ciclo com orçamento de tempo e memória; medido no próprio bridge e exposto em `governor_status` |
| RNF-17 | Falha de escrita do ledger não derruba o ciclo nem o pipe |

### 14.4 F0 refeita (segurança + fundações)

F0 passa a ter duas metades, ambas antes de F1:

1. **Segurança do bridge**: SEC-06 (DACL `SYSTEM+IU`), SEC-07 (store de nonces com janela e rejeição de repetição), SEC-05/RF-22 (`caller_pid` validado). Testes RED→GREEN como no SEC-01.
2. **Fundações**: `util/process_spawn.rs` + `check-windowless-spawns.mjs`; unificações de B8; esqueleto `hw/governor/` atrás de flag desligada, com thread própria, `catch_unwind` e orçamento; `policy.json` com esquema versionado.

Aceitação de F0: 12 checks verdes, novos gates verdes, zero spawns sem guarda, e o pipe do bridge recusa um cliente fora da sessão.

### 14.5 Edge cases a fechar antes de F1

| # | Caso | Decisão |
|---|---|---|
| 1 | PID reutilizado entre a amostra e o kill | Revalidar nome + hora de início antes de agir; abortar se mudou |
| 2 | Processo morre a meio do kill | Tratar `ERROR_INVALID_PARAMETER`/`ERROR_NOT_FOUND` como sucesso idempotente e registar |
| 3 | Disco cheio a escrever o ledger | Degradar (RF-21), nunca bloquear o ciclo |
| 4 | Relógio salta (NTP/DST) | Timestamps do ledger em UTC ms e ordem por sequência, não por relógio |
| 5 | Dois ciclos sobrepostos (relançamento do bridge) | Lock de instância única no ficheiro de estado |
| 6 | Política inválida ou parcial | Recusar a política e manter a última válida; evento `policy_rejected` |
| 7 | `pagefile` desligado por terceiros | Detectar e alertar, nunca repor sem aprovação (regra do dono 8.2.2) |
| 8 | Serviço protegido na allowlist | Recusar com mensagem; lista fechada |
| 9 | Toast indisponível (foco assistido, política) | Fallback para cartão na app e evento |
| 10 | Purga a meio | Operação idempotente; estado final sempre "governor desligado e ficheiros ausentes" |
| 11 | Duas instâncias de governor (tarefas Hermes ainda ligadas) | F2 desliga `MemGuard`/`DevReaper`/`McpReaper` no mesmo commit; o governor recusa correr se detectar as tarefas activas |
| 12 | Janela visível momentânea (processo a abrir UI) | Reamostrar `has_visible_window` imediatamente antes da acção |
| 13 | Sessão 0 / serviço protegido | Lista `never` + verificação de sessão |
| 14 | Amostra com 400+ processos | Orçamento e cache PDH; medir antes de F1 (RNF-02) |

### 14.6 Issues encontrados no log desde a última instalação (não estavam no registo da auditoria)

| ID | Severidade | Achado | Evidência |
|---|---|---|---|
| L-01 | S2 | O bridge elevado entra em **loop de falha**: 56 `schtasks /run MiControlElevated failed` + 56 `Scheduled task unavailable` + 17 re-register falhados em ~2,5 h. A tarefa `MiControlElevated` não existe desde a instalação de 18-Nov 20:39 e o self-heal não a cria sem elevação | `tauri-app.log`, desde 20:39 |
| L-02 | S2 | `[iot] EC command read_wifi_count failed: RET timeout` ×12 e `EC read failed for Fn-lock: Open IoT driver device` ×7 — leituras EC intermitentes | idem |
| L-03 | S3 | `[face.camera] FrameServer unavailable` ×7 — câmara ocupada por outro processo, sem fallback visível | idem |

L-01 entra no plano como pré-requisito de F0 (o governor depende do mesmo canal elevado) e deve ser fechado antes do governor, senão o novo ciclo herda o mesmo loop.

### 14.7 Nota sobre notificações e Overview

A UI não é sítio para log. O banner de erro saiu da sidebar para um painel "System log"; o primeiro bloco do Overview passa a ser o resumo vivo de hardware (CPU, GPU, RAM/commit, temperaturas, bateria), que é a fatia visível de RF-02 e a primeira entrega de F1.

---

## 15. Adenda de auditoria (2026-11-19, pós-avaliação)

Duas auditorias read-only antes de qualquer linha de governor: `audits/2026-11-19-security-governor/` (11 achados: 1 S0, 2 S1, 7 S2, 1 S3) e `audits/2026-11-19-architecture-governor/` (12 achados: 1 S1, 6 S2, 5 S3). Esta secção fecha os pré-requisitos; nada aqui reabre B1-B10.

### 15.1 O S0 que o PRD criava sem saber

**GSEC-02 (S0): o gate de elevação no save protege o comando, não o ficheiro.** O §8.1 promete que "depois do save nem o próprio utilizador o altera sem elevar de novo", mas `%PROGRAMDATA%\MiControl` tem `BUILTIN\Users: Write` herdado (SEC-04, provado). Qualquer processo do utilizador escreve `watchdogs\<id>.json` ou `policy.json`, e o governor SYSTEM executa o kill/stop_service que lá estiver. Correção obrigatória antes de F4 (e do primeiro save): quebrar a herança do diretório, DACL explícita por ficheiro (`SYSTEM` full, `Administrators` read, `Users` read), e **revalidar o descritor no load** — recusar carregar política/watchdog cuja DACL permita escrita a quem não seja SYSTEM/Administrators.

### 15.2 Pré-requisitos P1-P7 (entram em F0/F1, por ordem)

| ID | Pré-requisito | Fase |
|---|---|---|
| P1 | Fronteira real do bridge: DACL `SYSTEM+IU`, nonce consultado no caminho pipe (não só no ficheiro), `caller_pid` validado (GSEC-01, SEC-05/06/07) | F0 |
| P2 | Diretório do governor com herança quebrada + DACL explícita + revalidação no load (GSEC-02) | F0 |
| P3 | Chave do ledger **dedicada e SYSTEM-only** (não derivada de `elev_key.bin`, que o utilizador lê), key-id por linha, fail-closed: sem chave ou sem disco → sem acções mutantes (GSEC-03) | F1 |
| P4 | Contrato de kill com `pid + creation_time`, revalidação de `never`/janela/sessão no acto da acção, e ledger a distinguir `killed` de `already_gone` (GSEC-04) | F2 |
| P5 | Remover `restart_process` do conjunto fechado (re-lançar cmdline capturada = execução de comandos como SYSTEM); schema versionado, campos desconhecidos recusados, hash revalidado no load (GSEC-05) | F4 |
| P6 | `confirm` obrigatório em todos os comandos do §6.3, allowlist de serviços enumerada em código e linha de reversão no payload | F3 |
| P7 | Canal de alerta com a app fechada especificado (sessão 0 não faz toast; o repo não tem plugin de notificação), strings de processo tratadas como dados, rate-limit e tamanho máximo do ledger (GSEC-08) | F1 (design) |

### 15.3 Correções ao PRD vindas da arquitectura

| # | Correção | Efeito |
|---|---|---|
| 1 | **RF-11 não vai para `hw/startup.rs`** (esse só tem autostart): criar `hw/scheduled_tasks.rs` como dono único | Uma API para tarefas agendadas |
| 2 | **Não existe helper de spawn**: `util/process_spawn.rs` (U1) com `CREATE_NO_WINDOW` por omissão e timeout obrigatório (U2) | Fecha os flashes e os 98 `.output()` sem timeout |
| 3 | **24 definições de `CREATE_NO_WINDOW` em 16 ficheiros** — passam a ser uma constante do helper | Fim da cópia |
| 4 | **`sc.exe` em 5 ficheiros** (22+ spawns) vs `util/win_service.rs` nativo | U3 |
| 5 | **`schtasks` com 3 implementações** | U4 |
| 6 | **PDH com 4 pollers** — o governor seria o 5.º; RNF-01 exige ≤300 ms | U5: um motor, o governor consome |
| 7 | **`Result<_, String>` ×248** e 223 `map_err(format!` — código novo usa `HardwareError` | U9 |
| 8 | **`sys_opt.rs:1039-1075`** (reg.exe) pisca consola em cada toggle | Primeiro alvo do U1 |
| 9 | **`ecrdebug.tsx`**: DEV-only mas o chunk vai no build de produção | Corrigir o import |

### 15.4 Ordem de execução revista

1. **F0a** — P1 (bridge), P2 (ACL do governor), U1+U2 (spawn helper, migrar os 16 flashes reais, `sys_opt` primeiro), U4 (`schtasks`), gate de spawns (já ligado, baseline a esvaziar).
2. **F0b** — U3 (`sc.exe`), U5 (PDH único), U6 (`state_store`), U7 (`hmac_chain`), esqueleto do governor.
3. **F1** — observabilidade + P3 + P7; o bloco "Live usage" do Overview já entregue passa a ler `machine_snapshot`.
4. **F2** — memória e dev stacks + P4.
5. **F3** — tweaks + P6 (e o split de `elevated.rs` no início).
6. **F4** — watchdogs + MCP + tarefas + P5.

### 15.5 Registo de aceitação sem números redondos

O gate de spawns conta hoje **23 sítios sem guarda**; a auditoria de arquitectura classificou-os em **16 flashes reais, 5 intencionais, 3 não-Windows e 5 falsos positivos**. O baseline é um ratchet: a primeira meta é 16 → 0, com o helper a tornar a guarda implícita; depois o gate afina o classificador e o baseline fica vazio.
