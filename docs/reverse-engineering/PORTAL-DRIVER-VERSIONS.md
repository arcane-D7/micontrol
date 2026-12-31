# Versões dos pacotes do portal Xiaomi

Data da verificação: 2026-12-22. Modelo servido pelo portal: `TM2424`, com conteúdo CDN sob `P52`. Consulta read-only a `https://api2.service.order.mi.com/api/get_content?page_url=https://www.mi.com/service/notebook/drivers/TM2424`, com `Referer: https://www.mi.com/`. O envelope respondeu `code=200`; foram encontrados 24 itens. A versão foi considerada ausente quando não vinha no JSON e `version_from_url` não a inferia. O ID 1501 usa outro host, fora do allowlist atual da aplicação.

## Itens sem versão inferível

Tamanhos abaixo são os campos `description` da resposta da API. URLs e valores foram preservados tal como servidos. O item 1501 é listado para contexto, mas não é aceite pelo catálogo atual, pois não usa a CDN permitida.

| ID | Pacote | Tamanho | URL |
|---|---|---:|---|
| 1501 | Win11 系统恢复 | 19.72 GB | `https://mibook.cdn.pc.mi.com/website-storage/P52/ISO/MI_P52_RECOVERY_CN_RTM.zip` |
| 1504 | 应用商店 | 6.29 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/APP/MIAppStore/MIAppStore.zip` |
| 1505 | 应用宝小米电脑版 | 961.58 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/APP/MI_AOW/MI_AOW.zip` |
| 1506 | 应用软件 | 114.55 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/CN_应用软件/CN_应用软件.zip` |
| 1507 | AI创作 | 1.23 GB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/APP/XiaomiAICreator/XiaomiAICreator.zip` |
| 1508 | 无线网卡 | 42.39 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/Intel_WLAN_AX211/Intel_WLAN_AX211.zip` |
| 1509 | 集成显卡 | 1.04 GB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/Intel_PTL_GFX/Intel_PTL_GFX.zip` |
| 1510 | 声卡 | 357.70 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/Intel_PTL_Audio_ISST/Intel_PTL_Audio_ISST.zip` |
| 1511 | 蓝牙 | 22.53 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/Intel_BT_AX211/Intel_BT_AX211.zip` |
| 1512 | 指纹识别 | 5.60 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/Fingerprint_Goodix/Fingerprint_Goodix.zip` |
| 1513 | 英特尔ISH | 1.91 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/Intel_PTL_ISH/Intel_PTL_ISH.zip` |
| 1514 | NFC | 56.52 KB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/NFC/NFC.zip` |
| 1516 | IOT | 389.41 KB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/IOT/IOT.zip` |
| 1517 | 芯片组驱动 | 29.23 KB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/01.Intel_Chipset/01.Intel_Chipset.zip` |
| 1518 | 芯片组管理引擎 | 20.65 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/Intel_PTL_CSME/Intel_PTL_CSME.zip` |
| 1519 | 芯片组串行输入输出 | 606.59 KB | `https://cdn.cnbj1.fds.api.mi-img.com/mibook-drivers/Driver/P52/20260319/Intel_PTL_SerialIO.zip` |
| 1520 | 散热 | 67.03 MB | `https://cdn.cnbj1.fds.api.mi-img.com/mibook-drivers/Driver/P52/20260319/Intel_PTL_IPF.zip` |
| 1521 | 英特尔NPU | 29.48 MB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/Intel_PTL_NPU/Intel_PTL_NPU.zip` |
| 1522 | 英特尔平台监控技术 | 69.83 KB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/Intel_PTL_PMT/Intel_PTL_PMT.zip` |
| 1523 | 小米HDR | 25.59 KB | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/PTL_HDR/PTL_HDR.zip` |
| 1524 | BIOS | 11.1 MB | `https://cdn.cnbj1.fds.api.mi-img.com/mibook-drivers/BIOS/P52/20261127/XMAPT4B0P0B0B.zip` |

Os IDs 1502 e 1503 não constam na tabela porque a versão é inferível do nome do ficheiro URL: `3.0.4.289` e `5.8.0.57`, respectivamente. O ID 1515 também é inferível do URL, como `3.0.6`. Assim, 21 itens não têm versão inferível na resposta, incluindo o 1501 fora do allowlist; 20 são aceites pelo catálogo atual.

## DriverVer observado nos ZIPs

Downloads feitos apenas para `C:/Users/mafsc/AppData/Local/hermes/cache/scratch/portal-ver/`, em lotes máximos de dois ZIPs. Conteúdo listado e INF lidos com Python `zipfile`, sem extrair payloads ou instalar drivers.

| ID | ZIP e tamanho transferido | Conteúdo INF | DriverVer completo | Versão usada |
|---|---:|---|---|---|
| 1504 | 6,597,516 bytes | Sem INF; contém `MStore_1.0.5.2S_Setup.exe` | Não existe | Sem versão de driver |
| 1506 | 120,115,643 bytes | Sem INF; inclui `Readme.txt`, ficheiros DolbyVision e `XiaomiCloud-3.0.2-milaptop.exe` | Não existe | Sem versão de driver |
| 1516 | 398,736 bytes | `Drivers/IOT/IoTDriver.inf` | `DriverVer = 03/10/2026,25.0.0.9` | `25.0.0.9` |
| 1517 | 29,928 bytes | `Drivers/Chipset/PantherLakeSystem.inf`; `Drivers/Chipset/PantherLakeSystemNorthpeak.inf` | Ambos `DriverVer=07/18/1968, 10.1.56.27` | `10.1.56.27` |
| 1519 | 621,149 bytes | INF QuickI2C com `DriverVer = 08/19/2025,5.2.0.48`; vários INF SerialIO sem `DriverVer` | Vários/ausentes | Sem versão única segura para o pacote |
| 1520 | 70,282,213 bytes | INFs ACM, DTT, IGCL, IPF e PPM | `1.21.17.0`, `9.1.10003.555`, `16.1.0.257`, `2.3.20201.4882`, `1.0.00000.200` (com datas distintas) | Sem versão única segura para o pacote |

O ID 1516 é comprovado também por evidência independente no relatório `C:/Projects/xiaomi-re/audits/2026-12-13-unblock/UNBLOCK.md`, que regista o pacote IoTDriver instalado/staged com `DriverVer 03/10/2026 25.0.0.9`. Não se descarregaram os ZIPs de centenas de MB/GB 1505, 1507, 1509 e 1510. Não se atribui versão aos pacotes sem INF nem a arquivos com versões múltiplas.

## Decisão de implementação

Adicionado um mapa explícito e restrito ao modelo `TM2424`, IDs `1516` e `1517`, com a versão inferida do campo `DriverVer` de INF verificado. O mapa só preenche quando JSON e URL não forneceram versão. O campo público continua a receber a parte de versão do `DriverVer`, não a data. Sem downloads no caminho de produto. Os IDs 1504/1506 são aplicações sem INF; 1519/1520 contêm versões múltiplas; esses casos permanecem sem versão. Os restantes ZIPs não foram baixados e não são tratados como verificados.

Testes unitários verificam os dois valores, a restrição por modelo/ID e a preservação de versões existentes e de IDs sem evidência.
