# Validacao ao vivo dos catalogos de drivers Xiaomi

Data da observacao: 16 de dezembro de 2026.

A validacao foi executada manualmente com o teste ignorado `live_catalog_validation_against_xiaomi`. Os tres ZIPs foram descarregados do CDN real, abertos, e os `.cat` foram verificados por `WinVerifyTrust` no Windows. Todos os membros listados nos CATs foram validados, incluindo hashes PE para os ficheiros `.sys` e `.exe`.

| Pacote | URL | Tamanho | SHA-256 do ZIP | ETag | Entradas CAT | Hashes coincidentes / membros | Payload coberto pelo CAT | Assinatura do CAT |
|---|---|---:|---|---|---:|---:|---:|---|
| `IOT` | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/IOT/IOT.zip` | 398736 B | `7bb6a277b906fc4ee7fe3d0e540a9358763b4dbfbac49a046b502717e3c8bb20` | `261e59aebf0b4758aaaf23eea92c39d6` | 3 | 3 / 3 | 3 / 6 | valida (`WinVerifyTrust=true`) |
| `NFC` | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/NFC/NFC.zip` | 57880 B | `09cac782372d4910c186c9f052c4e81a70d0c17f7328fc68cf202e5048dad584` | `dfd6ed2ffd56dfe60a900680a113441c` | 2 | 2 / 2 | 2 / 5 | valida (`WinVerifyTrust=true`) |
| `01.Intel_Chipset` | `https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/01.Intel_Chipset/01.Intel_Chipset.zip` | 29928 B | `67ffba0eeff3120cdcdb70f0447cde3beb17ca6a8afd3542bcc41ccbf740b55d` | `121248bf841d9a7351334cdc9ab40093` | 2 | 2 / 2 | 2 / 5 | valida (`WinVerifyTrust=true`) |

## Cobertura confirmada e limites

- O CAT de IOT cobre `iotdriver.inf`, `iotdriver.sys` e `iotservice.exe`; os 3 hashes coincidiram. O ZIP inclui tambem `DeviceCheck.exe`, `install.bat` e `安装说明.txt`, sem hash correspondente no CAT.
- O CAT de NFC cobre `spbnfc.inf` e `ntag5driver.sys`; os 2 hashes coincidiram. O ZIP inclui tambem `DeviceCheck.exe`, `install.bat` e `安装说明.txt`, sem hash correspondente no CAT.
- O CAT de 01.Intel_Chipset cobre `pantherlakesystemnorthpeak.inf` e `pantherlakesystem.inf`; os 2 hashes coincidiram. O ZIP inclui tambem `DeviceCheck.exe`, `install.bat` e `安装说明.txt`, sem hash correspondente no CAT.
- A estrutura SPC usa `SPC_PE_IMAGE_DATA_OBJID` para imagens PE. O hash foi calculado pelo algoritmo Authenticode para PE, que exclui do fluxo hash o campo checksum e a tabela de certificados, e nao como SHA bruto do ficheiro.
- Os três CATs passaram `WinVerifyTrust` (`trusted=true`) no Windows. Resultado: 7/7 membros listados nos CATs validados e 3/3 assinaturas válidas. A Xiaomi nao cobre com estes CATs os auxiliares indicados acima; nao se afirma integridade criptografica para esses ficheiros do ZIP.
