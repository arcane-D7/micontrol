# Prova da origem do pacote de driver

O blocker agregado mantém o ID `origin_unverified`. A prova passa apenas com HTTPS, host Xiaomi permitido, SHA-256 esperado presente no catálogo e correspondência com o hash local calculado.

| Sub-condição | Resultado quando falha | Blocker | Teste |
|---|---|---|---|
| URL não usa HTTPS | `origin_not_https` | `origin_unverified` | `origin_proof_reports_each_failed_condition` |
| Domínio fora da lista Xiaomi permitida | `origin_domain_untrusted` | `origin_unverified` | `origin_proof_reports_each_failed_condition` |
| SHA-256 esperado ausente | `origin_sha_missing` | `origin_unverified` | `origin_proof_reports_each_failed_condition` |
| SHA-256 calculado diverge do esperado | `origin_sha_mismatch` | `origin_unverified` | `origin_proof_reports_each_failed_condition` |
| HTTPS, domínio permitido e SHA-256 correspondente | `origin_verified` | Nenhum blocker de origem | `origin_proof_reports_each_failed_condition` |
| SHA-256 presente no JSON do catálogo | Propagado para o item | Conforme a prova acima | `parser_preserves_optional_manifest_sha256` |
| SHA-256 ausente no JSON | Permanece `None` | `origin_unverified` com `origin_sha_missing` | `balanced_parser_ignores_braces_inside_strings_and_encodes_cjk` |
| Campo ausente em cache antigo | Deserializa como `None` | `origin_unverified` com `origin_sha_missing` | `cached_item_without_sha256_deserializes_as_missing` |

O campo `sha256` é opcional e tem `#[serde(default)]`, preservando a leitura de caches antigos. O teste direcionado passou: 18 testes, 0 falhas. Também passaram `cargo check --lib --features face`, `cargo clippy --lib --features face -- -D warnings`, `cargo fmt --check` e `git diff --check`, usando o target partilhado indicado. Não foi usada rede nem instalado qualquer driver.
