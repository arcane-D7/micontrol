# Diagnostico e correccao do Key Remapper

## Causa comprovada e impacto

A configuracao persistida dizia `Copilot Key → Right Ctrl`, mas gravava `vk: 162` (`0xA2`) e `extended: false`. `VK_LCONTROL` e `0xA2`; `VK_RCONTROL` e `0xA3`. O codigo confirma a diferenca em `src-tauri/src/hw/hotkeys/mod.rs`: `vk_to_scancode` trata `0xA2` como Left Ctrl e `0xA3` como Right Ctrl (linhas 650-664); o `SendInput` usa o `vk` e `extended` da configuracao (linhas 2269-2297). A aplicacao de Scancode Map usa os mesmos campos e, no log de 23/12 00:13:54, escreveu `(0x1D/0x00)`, sem prefixo E0, precisamente a codificacao de Left Ctrl. A chave do registo lida e `HKLM\\SYSTEM\\CurrentControlSet\\Control\\Keyboard Layout\\Scancode Map`; o binario esta aplicado, mas so produz efeito depois de reiniciar, o que e proibido nesta tarefa.

O diagnostico nao prova que esse erro unico explique a frase «as tres teclas nao funcionam». Os caminhos conhecidos para AI e Xiaomi continuam ligados: `HID_EVENT20 detail[1]=0x23/0x25` selecciona `ai_key`/`xiaomi_key` em `handle_hid_wmi_event` (linhas 2485-2606); os listeners WMI estavam inscritos, e o log confirma que Fn+F8 chegou ao listener. A camada Raw Input tambem encaminha VKs por `resolve_action` (1296-1300, 1622-1644). Porem, os usos Consumer observados `0x1749` e `0x1748` nao pertencem ao pequeno conjunto tratado por `dispatch_consumer_usage` (1413-1432), e os registos disponiveis nao associam esses usos a AI, Xiaomi ou Copilot. Nao os mapeei por conjectura.

O `HidRawReader` registou zero leitores nas duas enumeracoes (19/12 16:04:15/18), mas e uma via auxiliar, nao a unica: WMI, Raw Input e `RegisterHotKey` sao caminhos separados. Nao ha prova de que zero leitores seja a causa. O valor Win+Shift+F23 `ERROR_HOTKEY_ALREADY_REGISTERED` tambem nao invalida os outros IDs nem impede o caminho F23 simples, conforme o codigo e o log.

## Correcao

`migrate_config` agora repara a combinacao exacta que estava gravada: accao `RemapToKey { vk: 0xA2, extended: false }` com etiqueta `Copilot Key → Right Ctrl`. Converte-a para `vk: 0xA3, extended: true`. A migracao e em memoria ao carregar a configuracao; nao escreve no registo, nao escreve Scancode Map, nao pede UAC e nao reinicia o PC.

Foi acrescentado teste de regressao `copilot_right_ctrl_label_migrates_legacy_left_ctrl_vk`. Verificado RED antes da alteracao: falhou comparando 162/false com 163/true. Depois da correcao, passou.

## Estado observado e limites

- `hotkeys.json` actual corresponde a configuracao reportada, incluindo o Copilot `162/false`.
- A Scancode Map existe em HKLM e codifica dois mapeamentos para `0x1D/0x00` (Left Ctrl). Politicas de Copilot HKCU/HKLM estao presentes; `TaskbarMn=0` e `CopilotKey=0` em HKCU.
- Nao foi possivel consultar `get_hotkey_config`, `is_hook_active` e `get_remap_apply_state` pelo MCP: `%TEMP%\\tauri-mcp-4000.token` nao existe. A app `micontrol.exe` estava em execucao, mas sem o token nao houve autenticacao. Nao alterei o registo nem a configuracao da instalacao.
- Sem evento WMI detail `0x23`/`0x25` de uma tecla carregada, nao se pode afirmar que AI/Xiaomi chegaram ao handler nem identificar o destino correcto dos usos `0x174x`. A correcao confirmada resolve a incoerencia Copilot e nao e uma alegacao de validacao fisica das tres teclas.

## Verificacoes

- `cargo test --lib hw::hotkeys --features face`: 28 passaram.
- `cargo check --lib --features face`: passou.
- `cargo clippy --lib --features face -- -D warnings`: passou.
- `cargo fmt --check`: passou.
- Nao houve alteracoes TypeScript, por isso `tsc` e testes Vitest nao se aplicam.
- Nao foi executado build, deploy nem `check-error-catalog.mjs --update`.
