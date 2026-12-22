# RELEASE 0.2.23

## Âmbito

Preparação de `0.2.23` a partir de `v0.2.22`. A leitura do histórico confirmou 406 commits no intervalo. O CHANGELOG conserva o conteúdo preexistente de `[Unreleased]`, agora integrado na secção datada, e deixa uma secção `[Unreleased]` vazia. Não foi criada tag, release, publicação, push, build, deploy ou merge.

## CHANGELOG e suporte no histórico

| Secção e entrada | Commits de suporte |
| --- | --- |
| Added: utilização NPU atribuída e métricas Level Zero Sysman | `f071b2b`, `678220e` |
| Added: diagnósticos ISH, inventário WMI/WMAA e EC Log | `dcf5601`, `dc32f35`, `0ecfefe`, `5f7537e` |
| Added: catálogo por modelo, preparação read-only, versões INF e provas de instalação | `bf929de`, `d80adcc`, `741b835`, `84c8f86`, `1071508` |
| Changed: persistência no contexto do utilizador para limite de carga, brilho/perfil, protecção ocular e ventoinha | `215e3ad`, `71ec5f1`, `5d5628d`, `af6a054` |
| Changed: migração C4 para erros tipados | `8c5f876`, `66e4b73`, `efc6c35`, `883eb81`, `ae2e35d` |
| Changed: compatibilidade WebView2 dos tokens de cor | `ddeab90` |
| Changed: UI hairline, ícones e disposição da navegação | `000cb42`, `1979c5b`, `e7afac4` |
| Fixed: limites de carga, queries WMI, waits de processos, polling, threads de serviço e limpeza WMI antes de terminar threads | `84c65c0`, `24e294b`, `26342d3`, `41faf8b`, `8f07871`, `ebb365c` |
| Fixed: retry de stalls transitórios em escritas WMAA | `dfd1616` |
| Fixed: estados honestos para leituras stale ou indisponíveis e escritas sem prova | `dc32f35`, `41faf8b`, `896454b`, `abc7103`, `24245b1`, `c32c7b8` |
| Fixed: razão de kill do watchdog persistida antes da terminação | `775f437`, `0577772` |
| Fixed: estados runtime da bateria, BIOS, consola IoT e cartão EC Log | `041ab48` |
| Security: assinatura, revogação por rede, origem esperada e cobertura de membros CAT | `f2bac3c`, `89d7253`, `84c8f86`, `0395fac` |
| Security: autenticação da pipe EC RAM, allowlists para comandos BIOS e validação de URL por hostname | `edc6bac`, `4afd342`, `61bd589` |

## Ficheiros de versão

- `package.json`: `0.2.23`.
- `src-tauri/Cargo.toml`: `0.2.23`.
- `src-tauri/tauri.conf.json`: `0.2.23`.
- `src-tauri/Cargo.lock`: pacote `micontrol` actualizado para `0.2.23`. O script de sincronização não altera o lockfile, por isso a versão foi alinhada directamente.

## Gates

- `node scripts/sync-version.cjs --check`: passou, todas as versões concordam em `0.2.23`.
- `pnpm run version:check`: passou, `All versions agree: 0.2.23`.
- `node scripts/check-no-em-dash.mjs`: passou, sem U+2014 em valores i18n, texto TypeScript ou comentários de código.
- `git diff --check`: passou depois das alterações, incluindo este relatório.

## Resultado

Commit obrigatório: `chore(release): prepare 0.2.23`. Sem tag nem publicação.
