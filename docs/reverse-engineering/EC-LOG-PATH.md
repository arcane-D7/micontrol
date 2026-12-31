# EC Log: caminho de leitura sem driver novo

## Conclusao

Na evidencia inspeccionada, nao ha um caminho disponivel e demonstrado para ler o EC Log atraves do `IoTDriver.sys`/`IoTSvc` instalado sem contornar a verificacao de identidade ou enviar comandos de escrita ao EC. A UI deve continuar a responder `unavailable`; nao se deve converter a leitura das janelas fixas em dados do log.

Isto nao prova que o hardware nao consiga servir o protocolo por outra interface. Prova que nenhum endpoint suportado ou autorizado para GETCOUNT/READPAGE foi encontrado nos artefactos e fontes consultados. Ha uma possibilidade teorica de emitir o protocolo com um cliente autorizado que use o `IoTDriver`, mas nao foi demonstrada e nao satisfaz as restricoes desta tarefa.

## Evidencia no worktree

- `src-tauri/src/hw/ec_log.rs:3-7` define registos de 8 bytes, capacidade de 416 e a razao de indisponibilidade. `parse_records` descodifica bytes fornecidos; nao tem backend de leitura. `src-tauri/src/commands/hardware.rs:328-330` devolve directamente `unavailable_diagnostics()`.
- `src-tauri/src/hw/ecram.rs:44-51, 102-105` documenta os IOCTLs `0x22E000` (leitura) e `0x22E004` (escrita), com estrutura de endereco fisico, tamanho e dados. `src-tauri/src/hw/ecram.rs:17-32` lista as janelas permitidas: `0xFE0B0F00+0x80`, `0xFE0B0AB8+8` e `0xFE0B0E00+0x100`. A janela CMD/ARG e DATA do protocolo ficam dentro dessas janelas, mas a allowlist por si so nao implementa o protocolo nem prova que a leitura funciona.
- `src-tauri/src/hw/ecram.rs:1253-1259` identifica `\\.\pipe\ecram_service` como pipe JSON separado do pipe MCPI. A API apresentada em `src-tauri/src/hw/ecram.rs:1550-1622` so faz a operacao `read` por endereco/tamanho.
- `src-tauri/src/bin/ecram_service.rs:1939-2058,2148` faz dispatch de `read`, `iot_get` e comandos enumerados; nao existe comando GETCOUNT/READPAGE nem uma operacao para o protocolo XiaomiEcIo. Os comandos `iot_get` validos sao identidade/Wi-Fi, nao paginas de EC Log.
- `src-tauri/src/hw/iotservice.rs:52-69,79-160` documenta o pipe `\\.\pipe\LOCAL\IoTService_IPC_Broker`, enquadramento MCPI de 16 bytes e tipos conhecidos. A lista inclui consultas de dispositivo/Wi-Fi e notificacoes EC, mas nao GETCOUNT/READPAGE. `0x5001` e `0x5002` sao notificacoes nao confirmadas, nao uma API de leitura do log.
- `src-tauri/src/hw/ecram.rs:10-16,28-32` documenta o gate de processo do driver: caminho DriverStore e nome `IoTService.exe`. `src-tauri/src/hw/ecram_service_mgmt.rs:860-864` confirma que o servico proprio procura/usa esse nome e localizacao para passar o gate. Nao foi usada nem recomendada falsificacao de identidade.

## Evidencia de protocolo e engenharia reversa existente

- `C:/Projects/xiaomi-re/bank/report__ec-firmware/LIVE-LOG.md:3-19` regista 13 paginas/416 registos e o formato, e indica que a captura GETCOUNT/READPAGE foi feita com `XiaomiEcIo.sys` instalado temporariamente. A pagina activa nao deu ACK. Este artefacto nao documenta suporte do IoTDriver nem do pipe IoTSvc.
- `C:/Projects/xiaomi-re/audits/2026-12-13-unblock/UNBLOCK.md:61-67` diz que as janelas IoTDriver cobrem as posicoes CMD/ARG/DATA, mas ressalva explicitamente que o IoTDriver nao cobre todo o intervalo do XiaomiEcIo e que a execucao GETCOUNT/READPAGE por um cliente autorizado e apenas uma deducao, nao uma leitura reproduzida. O mesmo registo identifica o gate XiaomiEcIo por prefixo `XiaomiPc` e rejeita contorná-lo por renomeacao/impersonacao.
- `C:/Projects/xiaomi-re/audits/2026-12-13-unblock/UNBLOCK.md:71-75` nao encontrou interface ACPI/WMI generica de leitura para a janela; classifica outras interfaces como nao demonstradas, nao como impossiveis.
- `C:/Projects/xiaomi-re/bank/report__me-csme/LIVE-PROBE.md` trata ME/CSME e nao documenta GETCOUNT/READPAGE nem um endpoint EC Log, portanto nao acrescenta um caminho aplicavel.

## O que falta para tornar a leitura viavel

1. Uma API/documentacao suportada da Xiaomi PC Manager/IoTSvc que exponha GETCOUNT e READPAGE, ou uma alteracao autorizada do servico instalado que os implemente.
2. Prova de que o chamador pode usar legitimamente o IoTDriver existente sem falsificar nome/localizacao e sem instalar/substituir drivers.
3. Uma especificacao e verificacao segura do ciclo de comandos no EC. A cobertura de enderecos nao basta: GETCOUNT/READPAGE envolvem o protocolo CMD/ARG/DATA, e nao foi demonstrado que a leitura isolada desses enderecos devolva paginas. Nenhum comando foi emitido nesta investigacao.

A proxima verificacao legitima e obter uma API suportada ou autorizacao/documentacao para o servico existente. Ate la, manter `unavailable` com a razao especifica atual e a representacao honesta.