# Provas de preparação de drivers

| Prova | Estado | Limitação actual |
|---|---|---|
| Cobertura CAT de INF e SYS | Parcial, bloqueada por `catalog_unreadable` | A leitura dos membros e dos hashes do CAT ainda não está ligada. A decisão mantém a prova falsa, mesmo quando existe um `.cat`. |
| Assinatura do catálogo | Não implementada, bloqueada por `catalog_untrusted` | Falta `WinVerifyTrust` em `WTD_CHOICE_CATALOG` e `WTD_REVOKE_WHOLECHAIN`. |
| Assinatura embutida do SYS | Parcial | A chamada usa `WinVerifyTrust` com `WINTRUST_ACTION_GENERIC_VERIFY_V2`, mas falta a política de revogação/identidade exigida para concluir a prova. |
| Match de Hardware ID | Parcial | A comparação actual usa inventário WMI já existente, não `SetupDiGetClassDevs` e `SPDRP_HARDWAREID`. |
| Versão mais recente | Parcial | Comparação de versões sem acesso `SPDRP_DRIVER` à INF actualmente instalada. Igual ou inferior bloqueia com `not_newer`. |
| Origem HTTPS e SHA-256 esperado | Não implementada, bloqueada por `origin_unverified` | O modelo de catálogo fornece URL e metadados de manifesto, mas não publica um SHA-256 esperado para comparar. |

A resposta agora inclui provas com IDs estáveis e `can_install` reflecte a decisão. A decisão não executa instalação. **Este trabalho está incompleto e não deve ser integrado como prova real de elegibilidade:** as provas CAT e SetupAPI não estão implementadas, e a origem nunca passa sem SHA-256 esperado no catálogo. Não foi registado qualquer comando em `lib.rs`.
