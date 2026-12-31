# Leitura de membros de CAT

O `driver_prepare` lê o ficheiro `.cat` selecionado e percorre a estrutura ASN.1 DER do PKCS#7, incluindo conteúdo DER encapsulado em OCTET STRING. O parser extrai strings BMPString (UTF-16 big-endian), UTF8String, PrintableString e IA5String que terminem em `.inf`, `.sys`, `.dll`, `.exe` ou `.cat`. Os resultados ficam apenas com o nome do ficheiro e em minúsculas; a comparação com os membros requeridos continua case-insensitive e ignora caminhos.

Esta é uma descoberta heurística de nomes: não valida o atributo Authenticode específico, a assinatura PKCS#7, nem os hashes individuais que ligam cada membro ao catálogo. Essa verificação dos hashes por membro fica por provar e deve ser feita numa vaga posterior. Se não existir exatamente um CAT, se a leitura falhar ou se o ASN.1 estiver truncado/inválido, a lista fica vazia e a prova `catalog_unreadable` falha com o motivo disponível.

## Testes

- Fixture ASN.1 sintética com caminho/nome `.inf` em BMPString e `.sys` em IA5String.
- Confirmação de cobertura com diferenças de maiúsculas/minúsculas.
- Buffer ASN.1 truncado rejeitado.
- Comando: `cargo test --lib hw::driver_prepare --features face` (10 testes passaram).
