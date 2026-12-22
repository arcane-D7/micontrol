# NPU Level Zero Sysman findings

## Ambito e ambiente

Prova exclusivamente de leitura em Windows 11 build 26200, Python 3.14.9 x64, processo sem elevação. Carregada `C:\Windows\System32\ze_loader.dll`; o ficheiro existe. `zeInit(1)` e `zesInit(0)` devolveram `0x00000000`. Não foram usadas chamadas de escrita, UAC, ETW ou instalação de drivers.

A enumeração Level Zero devolveu 1 driver e 1 device. `zesDeviceGetProperties` devolveu `0x00000000`; os campos iniciais observados foram `vendorId=0x8086`, `deviceId=0xB03E`, correspondendo à NPU indicada no pedido. A enumeração Sysman confirmou o mesmo dispositivo.

## Chamadas e resultados

| Chamada / enumeração | Resultado | Valor observado |
|---|---:|---|
| `zeInit(1)` | `0x00000000` | sucesso |
| `zeDriverGet` | `0x00000000` | 1 driver |
| `zeDeviceGet` | `0x00000000` | 1 device |
| `zesInit(0)` | `0x00000000` | sucesso |
| `zesDriverGet` | `0x00000000` | 1 driver Sysman |
| `zesDeviceGet` | `0x00000000` | 1 device, PCI `8086:B03E` |
| `zesDeviceEnumTemperatureSensors` | `0x00000000` | 0 sensores |
| `zesTemperatureGetState` | não chamada | sem handles de temperatura |
| `zesDeviceEnumFrequencyDomains` | `0x00000000` | 2 domínios |
| `zesFrequencyGetState` domínio 0 | `0x00000000` | request 1000 MHz, TDP 2500 MHz, efficient 900 MHz, actual 1000 MHz, throttleReasons 0; currentVoltage -1 (desconhecida) |
| `zesFrequencyGetState` domínio 1 | `0x00000000` | request 600 MHz, TDP 1200 MHz, efficient 600 MHz, actual 600 MHz, throttleReasons 0; currentVoltage -1 (desconhecida) |
| `zesDeviceEnumMemoryModules` | `0x00000000` | 1 módulo |
| `zesMemoryGetState` | `0x00000000` | health 1; free e size devolvidos, sem interpretação adicional nesta prova |
| `zesDeviceEnumPowerDomains` | `0x00000000` | 1 domínio |
| `zesPowerGetEnergyCounter` | `0x00000000` | energy 930469175457 µJ; timestamp 2980163121754 µs |
| `zesDeviceEnumEngineGroups` | `0x00000000` | 3 grupos |
| `zesEngineGetActivity` grupo 0 | `0x00000000` | activeTime 8298136766; timestamp 1383307760470 |
| `zesEngineGetActivity` grupo 1 | `0x00000000` | activeTime 408796; timestamp 1383307760652 |
| `zesEngineGetActivity` grupo 2 | `0x00000000` | activeTime 389967959; timestamp 1383307760761 |

Os dois estados de frequência e os contadores de energia/atividade são valores concretos devolvidos pelo Sysman no handle do device identificado. O contador de energia é energia acumulada, não potência instantânea; potência média requer pelo menos duas leituras válidas e cálculo de delta. Os tipos/identidade dos dois domínios de frequência ainda não foram consultados via `zesFrequencyGetProperties`.

## Resultado funcional e pendências

A superfície Sysman está disponível neste sistema e devolve frequência, energia acumulada e atividade. Não há sensores de temperatura enumerados, logo temperatura continua indisponível neste dispositivo/build através desta API.

**A integração Rust não foi implementada.** Por isso não foram corridos os gates Rust nem criado commit. Também não se deve expor já os dois números de frequência como uma única frequência da NPU sem identificar os domínios com `zesFrequencyGetProperties`; a potência média exige amostragem/delta e tratamento de rollover/intervalo inválido. A próxima implementação deve carregar a DLL dinamicamente, filtrar PCI `8086:B03E`, identificar domínios, devolver `unknown` quando ausentes/erro e usar backend falso em testes.

A tentativa preliminar de `zesDeviceGetState` passou um `stype=0` e devolveu `0x78000003` (`ZE_RESULT_ERROR_INVALID_ENUMERATION`). Essa tentativa estava mal inicializada e não é evidência de falha do getter; não foi repetida com a estrutura corretamente inicializada.
