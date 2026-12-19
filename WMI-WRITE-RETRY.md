# Retry de stalls WMAA em writes

## Causa

O erro de producao `0x80041002` e `WBEM_E_NOT_FOUND`, um stall transitorio do provider WMI enquanto este reconstroi os parametros do metodo. Os caminhos `wmi_read` e `wmi_read_patient` ja repetiam este erro, mas `wmi_write` devolvia a falha imediatamente. Isto fazia um write de threshold de carga falhar perante um stall que normalmente desaparece numa chamada seguinte.

O predicado de retry continua estrito: apenas mensagens que contenham `0x80041002` sao retentadas. Erros de permissao (`0x80041003`) e de classe invalida (`0x80041010`) continuam a falhar sem espera.

## Budget

Writes usam tres tentativas no total, com backoff linear de 200 ms e 400 ms. O pior caso acrescenta 600 ms de espera, menos que o budget patient dos reads. Repetir o mesmo codigo WMAA de threshold ou modo e idempotente, pelo que reenviar o write depois do stall e seguro.

## Testes

Os testes exercitam `wmi_write_with_retry` com sleep injectado, sem chamar WMI:

- stall transitorio uma vez e sucesso na segunda chamada, com um sleep de 200 ms;
- stalls persistentes, com tres chamadas e sleeps de 200/400 ms antes de devolver `Err`;
- erro nao transitorio, com uma chamada e sem sleeps.

Os gates pedidos sao `cargo check --lib --features face`, `cargo test --lib hw::wmi_ec --features face`, `cargo clippy --lib --features face -- -D warnings` e `cargo fmt --check`.
