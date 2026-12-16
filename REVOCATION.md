# Politica de revogacao da assinatura

A verificacao Authenticode do atualizador exige a verificacao da cadeia completa e consulta de revogacao pela rede, conforme decisao do dono. Uma verificacao que nao consiga obter os dados de revogacao falha fechada: o pacote nao e considerado confiavel, mas o estado e reportado como `unreachable`, distinto de assinatura invalida ou certificado revogado.

## Codigos WinVerifyTrust

| Codigo HRESULT | Estado | Significado |
|---|---|---|
| `0x00000000` | `ok` | WinVerifyTrust validou a assinatura e a verificacao pedida. |
| `0x800B010C` (`CERT_E_REVOKED`) | `revoked` | Certificado revogado; recusa definitiva. |
| `0x80092010` (`CRYPT_E_REVOKED`) | `revoked` | Certificado revogado; recusa definitiva. |
| `0x800B0111` (`TRUST_E_EXPLICIT_DISTRUST`) | `revoked` | Certificado explicitamente nao confiavel; recusa definitiva. |
| `0x800B010D` (`CERT_E_UNTRUSTEDTESTROOT`) | `not_checked` | Cadeia termina numa raiz de teste não confiável; não é uma falha de rede. |
| `0x800B010E` (`CERT_E_REVOCATION_FAILURE`) | `unreachable` | Falha ao verificar revogação; não foi possível confirmar. |
| `0x80092013` (`CRYPT_E_REVOCATION_OFFLINE`) | `unreachable` | Fonte de revogação offline; não foi possível confirmar. |
| Outro erro | `not_checked` | Falha da assinatura/confianca que nao foi identificada como revogacao. |

## Politica WinTrust e custo de rede

O SDK define `WTD_REVOKE_WHOLECHAIN` como `1` e `WTD_REVOCATION_CHECK_CHAIN` como `0x40`. `0x10` é `WTD_REVOCATION_CHECK_NONE`, que desativa a verificação de revogação. Também há uma discrepância nos códigos fornecidos no pedido: `0x800B010D` é `CERT_E_UNTRUSTEDTESTROOT`, não um erro de rede; `CRYPT_E_REVOCATION_OFFLINE` é `0x80092013`. Estes mapeamentos seguem os HRESULTs reais do Windows para não transformar uma raiz de teste não confiável numa falha de rede.

A combinação pede verificação de revogação para a cadeia completa e pode exigir consultas CRL/OCSP aos pontos de distribuição indicados nos certificados.

Consequencia operacional: uma verificacao pode demorar mais ou falhar quando a rede, proxy, DNS ou servidor CRL/OCSP estiver indisponivel. Pode haver transferencias de CRL ou pedidos OCSP durante cada verificacao; nao ha custo monetario fixo conhecido, mas ha latencia e consumo de rede dependentes da cadeia, cache e endpoints do certificado. Nao foi feita nenhuma verificacao contra CRL real nos testes.
