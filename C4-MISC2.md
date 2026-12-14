# C4-MISC2: migração de erros

## Antes / depois

| Ficheiro | `Result<_, String>` antes → depois | Alteração |
|---|---:|---|
| `src-tauri/src/hw/color_calibration.rs` | 5 → 0 | Helpers WCS/ICM passaram a `HardwareResult`; erros preservados como `HardwareError::Other`. |
| `src-tauri/src/hw/nfc_pairing.rs` | 3 → 0 | Serialização e validação NDEF passaram a `HardwareResult`; mensagens de validação mantidas. Atualizado o comando chamador e testes para `to_string()`. |
| `src-tauri/src/hw/iotservice.rs` | 3 → 0 | Helpers de encriptação/desencriptação passaram a `HardwareResult`; mantidos o formato e o fluxo AES-GCM. |
| `src-tauri/src/hw/hotkeys/mod.rs` | 3 → 0 | Validação de caminho e concessão de consentimento passaram a `HardwareResult`; mantidos os critérios de allowlist e consentimento. |
| `src-tauri/src/hw/ecram.rs` | 3 → 0 | Abertura e pedidos ao pipe passaram a `HardwareResult`; erros String remanescentes foram adaptados na fronteira. |
| `src-tauri/src/commands/privacy.rs` | 3 → 0 | Comandos Tauri passaram a devolver `ErrorResponse`, mantendo as mensagens através de `From<String>`. |

Total do allowlist: **94 → 74** ocorrências. As seis entradas acima passaram a zero.

## Verificação

- `cargo check --lib --bins --features face`: passou após cada ficheiro e na verificação final.
- `cargo clippy --lib --features face -- -D warnings`: passou.
- `cargo fmt --check`: passou.
- `node scripts/check-error-catalog.mjs`: passou, 39 códigos e 74 ocorrências legadas.
- Testes focados: color_calibration 15 passaram / 1 ignorado; nfc_pairing 11 passaram; iotservice 29 passaram; hotkeys 27 passaram; ecram 39 passaram / 2 ignorados; privacy não tem testes focados (0 testes encontrados).

Os testes ignorados exigem o serviço ECRAM/dispositivo real ou alteram a associação ICC do sistema. O check Cargo emitiu o aviso já existente sobre placeholder temporário para `micontrol_setup.exe`; terminou com sucesso.

## Commits

- `44d760e` `refactor(errors): type color calibration errors`
- `7d69941` `refactor(errors): type NFC pairing errors`
- `8e3901a` `refactor(errors): type IoT encryption errors`
- `6761508` `refactor(errors): type hotkey validation errors`
- `8d1e1fb` `refactor(errors): type ECRAM pipe errors`
- `54581a5` `refactor(errors): type privacy command errors`
