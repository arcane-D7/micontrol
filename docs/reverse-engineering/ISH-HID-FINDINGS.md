# ISH HID: resultados da investigação de leitura

## Conclusão

Nesta sessão não foi demonstrado um caminho de utilizador que leia o descritor ou feature reports da coleção HID `VEN_8086&DEV_E448`. Não há valores de reports que possam ser usados com segurança para implementar uma leitura em `hw/ish_sensors.rs`. Não foi feita qualquer escrita no device, instalação/remoção de drivers, alteração de Secure Boot, build, deploy, merge ou push.

## Evidência e vias

| Via | Observação/resultado | Limite |
| --- | --- | --- |
| Registo `HKLM\SYSTEM\CurrentControlSet\Enum\HID\VID_8087&PID_0AC2\7&e3cce6f&0&0000\Device Parameters` | `reg query /s` encontrou apenas `WUDF` e `WUDFDiagnosticInfo`; não existem valores de descritor nessa chave. O dispositivo aparece como `HID Sensor Collection V2`, serviço `WUDFRd`. | A ausência de valores no registo não prova que o descritor não esteja acessível pelo stack HID. |
| Registo da coleção vendor-defined `VEN_8086&DEV_E448` | A instância `HID\VEN_8086&DEV_E448&SUBSYS_24241D72&REV_01&Col02\4&a5f9d16&0&0001` está `Started` (confirmado por `pnputil /enum-devices /class HIDClass`). `HardwareID` confirma usage page `FF00`, usage `0001`. A chave `Device Parameters` não expõe valores. | Não foi obtido descritor nem report a partir do registo. |
| `CreateFile` + `HidD_GetAttributes` / `HidD_GetPreparsedData` | O relatório existente `C:/Projects/xiaomi-re/bank/report__ish/HID-ACCESS.md`, fornecido no contexto, regista que `CreateFile` abre, mas ambas as chamadas falham com Win32 `1168` (`ERROR_NOT_FOUND`), com e sem elevação. | Resultado do relatório fornecido; não foi repetido nesta sessão. |
| `IOCTL_HID_GET_COLLECTION_INFORMATION`, `IOCTL_HID_GET_COLLECTION_DESCRIPTOR`, `IOCTL_HID_GET_REPORT_DESCRIPTOR` | Não executados nesta sessão. | É necessária enumeração fiável do path da interface HID por SetupAPI e uma sonda `DeviceIoControl` só de leitura. Não se pode concluir que estes IOCTLs falhem com base no resultado de `HidD_GetPreparsedData`. |
| `SetupDiGetClassDevs` + `SetupDiGetDeviceRegistryProperty` | A enumeração PnP da classe HID confirmou a instância `VEN_8086&DEV_E448` iniciada; a consulta do registo confirmou a hardware ID e usage page descritas acima. Não foi feita uma chamada direta às funções SetupAPI nem obtido path de interface. | A propriedade de registo não fornece o descritor HID. |
| `HidP_GetCaps` | Não executado. | Requer preparsed data utilizável, que não foi obtida. |
| `HidD_GetFeature` / `IOCTL_HID_GET_FEATURE` | Não executados. | Sem path de interface e sem tamanho/ID de report comprovados, uma sonda não foi feita; não foi enviado `SetFeature` nem qualquer pedido de escrita. |
| IOCTL candidato `0x00225024` | Não enviado, conforme o relatório fornecido e o âmbito desta investigação. | Continua por validar. |

## Estado de `hw/ish_sensors.rs`

O módulo lê sensores através de `Windows.Devices.Sensors` (WinRT), com consentimento explícito e verificação de frescura dos timestamps. Não contém acesso HID directo nem parsing de feature reports. Como esta investigação não produziu dados HID legíveis, o módulo ficou inalterado e não foi acrescentada uma implementação especulativa.

## Próximo passo seguro

Para fechar as vias ainda abertas, obter o path de interface da coleção por SetupAPI e executar uma ferramenta descartável que faça apenas `CreateFile` com acesso de leitura e os três IOCTLs de consulta de descriptor/collection, registando `GetLastError` imediatamente após cada falha. Depois, só se um report ID e comprimento forem provados, testar um único `HidD_GetFeature`/`IOCTL_HID_GET_FEATURE` de leitura com buffer dimensionado. Não usar `SetFeature` nem o IOCTL `0x00225024` nesta investigação.
