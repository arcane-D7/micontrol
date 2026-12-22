# WMI EC read: análise da causa raiz

## Veredicto

A causa raiz do `0x80041002` **não ficou provada**. A evidência localiza a falha no preenchimento do objecto de parâmetros de `MiInterface` (`IWbemClassObject::Put("InData")`), antes da invocação do método WMI. Não prova, porém, se o provider está degradado, se a definição dos parâmetros diverge da instância, ou se existe uma condição de contexto/permissão no processo elevado. Não alterei código nem escolhi uma correcção por conjectura.

## Cadeia de prova

1. **Percurso da chamada.** `commands/hardware.rs:815-825` envia `wmi_ec_read` ao bridge elevado. `elevated.rs:1513-1527` valida a combinação de argumentos e chama `hw::wmi_ec::wmi_read`. Para as falhas registadas, os argumentos são `fun2=0x0800`, `fun3=0x0000`.
2. **Alvo WMI configurado.** `hw/wmi_ec.rs:1-7` documenta `MICommonInterface.MiInterface` no namespace `ROOT\\WMI`. A função abre a cache WMI, consulta `SELECT * FROM MICommonInterface WHERE Active = TRUE`, obtém o caminho da instância, pede a assinatura de `MiInterface`, cria o objecto de parâmetros, e executa `Put("InData")` antes de `ExecMethod` (`:324-610`).
3. **Fase exacta da falha.** O log da app contém 418 linhas de falha para `wmi_ec_read`, entre `2026-12-18T14:04:05.488Z` e `2026-12-21T00:14:09.073Z`. Em 410 linhas, o erro é explicitamente `wmaa stage=put fun2=0x0800 fun3=0x0000 hresult=0x80041002`. Logo, nesses casos o HRESULT é devolvido em `params.Put("InData")`, não em `ExecQuery`, obtenção da instância, `GetMethod`, `SpawnInstance` ou execução de `MiInterface`. As restantes oito falhas do comando não foram classificadas como `stage=put` por esta contagem.
4. **Retry não recupera estes casos no log.** `wmi_read` tenta até três chamadas com espera de 200 e 400 ms (`hw/wmi_ec.rs:760-865`). As falhas persistem até ao erro final serializado pelo bridge. O tempo total registado varia: o primeiro exemplo demorou 2727 ms e o último 2760 ms. Os 2,7 s totais incluem o percurso do bridge, portanto não são uma medição isolada da duração de `Put`.
5. **Quem faz polling.** `hw/fan.rs:877-944` mostra que o modo EC é pedido pelo caminho de fan UI via `wmi_ec_read(fun2=0x0800, fun3=0)`. Há cache TTL de 3 s; o comentário indica polling da UI a cada 2 s. A cache evita chamadas em cada tick, mas não impede a repetição depois de expirar. Isto explica a exposição repetida do erro, não a causa interna do WMI.
6. **Observação CIM em leitura.** Na máquina, `Get-CimClass -Namespace root/WMI -ClassName MICommonInterface` devolveu a classe `MICommonInterface`; a representação da classe expôs o método `MiInterface`. `Get-CimInstance -Namespace root/WMI -ClassName MICommonInterface` falhou com `Access denied` (`0x80041003`) no contexto não elevado. Isto confirma que a leitura CIM normal não consegue enumerar a instância, mas não prova que o bridge elevado também esteja sem acesso, nem permite confirmar as propriedades/instância activa em contexto SYSTEM. A leitura de `BatteryStatus` respondeu `PowerOnline=True`, `Charging=False`, `Discharging=False`, `RemainingCapacity=61543` no momento da sonda (`2026-12-22T11:09Z`).
7. **Auditoria fornecida.** `C:/Projects/xiaomi-re/audits/2026-12-19-charge-bug/CONTEXT-AUDIT.md` identifica `wmi_ec_read` como uma leitura WMI elevada sem escrita de store per-user. Não contém prova sobre a disponibilidade da instância ou o erro `Put`.

## O que a evidência não permite concluir

- `WBEM_E_NOT_FOUND` aqui significa que a operação que falhou não encontrou o elemento/propriedade esperado; por si só, não identifica a causa como classe ausente. A classe e o método são visíveis via metadados, e o log aponta para `Put("InData")`.
- O comentário de `hw/wmi_ec.rs:441-445` atribui falhas de `Put` a estado degradado do provider, correlacionado com `__Path` indisponível. A linha de erro vista pelo bridge não inclui o `instance_path`, e a sonda não conseguiu ler a instância como utilizador normal. A correlação não foi independentemente demonstrada nesta recolha.
- O comentário de `commands/system.rs:72-76` sobre 18 451 leituras bem-sucedidas e um bloqueio temporal refere-se a `hw::adapter_power`/`wmi_ec_read_adapter_power`, isto é, outro registo (`fun2=0x1000`, `fun3=0x0006`). Não demonstra que a causa de `wmi_ec_read` seja igual.
- Não há prova de correlação com AC/bateria, sleep/resume ou reboot. A sonda de estado de energia foi uma amostra isolada. O último arranque observado foi `2026-11-17 23:47:35`; não foi reiniciado o computador nem comparada uma leitura elevada antes/depois de reboot.
- O ficheiro de log consultado termina em `2026-12-21T00:14:09Z`; não contém linhas mais recentes apesar de a máquina e o ficheiro estarem datados de `2026-12-22`. Não inferi o estado posterior a partir da ausência de entradas.

## Próxima prova necessária

Para fechar a causa sem alterar hardware, recolher no processo/identidade do bridge elevado, em modo só leitura, uma sequência correlacionada de: consulta da instância activa (`Active=True`), `__Path`/`__RELPATH`, assinatura e parâmetros de `MiInterface`, e leitura WMAA `0x0800/0x0000` repetida em estado normal e após uma transição natural de energia/sleep. Guardar o HRESULT por etapa e confirmar se `Put("InData")` falha com a mesma instância/assinatura. A sonda não deve executar métodos de escrita nem provocar UAC. Só com esses dados se pode distinguir uma falha de provider de uma divergência/ausência do parâmetro `InData`.

## Alterações e validação

- Ficheiros de código alterados: nenhum.
- Ficheiro criado: `WMI-EC-READ-ROOT-CAUSE.md`.
- Não corri builds, deploys, gates ou comandos que escrevam em hardware. Não fiz commit porque não existe fix provado para implementar.
