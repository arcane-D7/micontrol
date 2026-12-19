# Build metadata

## Causa

`build.rs` executava apenas `git rev-parse --short HEAD` através do `git` encontrado no `PATH`. No build de 19/12, o alias `git.exe` do bundle Hermes em `C:\Program Files\WindowsApps\...` falhava ao ser iniciado por um processo nativo com `Access is denied (os error 5)`. Como qualquer falha resultava em `unknown`, o commit não era incluído nos metadados. O `git.exe` instalado em `C:\Program Files\Git\cmd\git.exe` foi confirmado funcional.

## Ordem de resolução

1. Executa `git rev-parse --short HEAD` através do `PATH`.
2. No Windows, tenta `C:\Program Files\Git\cmd\git.exe` e `C:\Program Files\Git\bin\git.exe`.
3. Sem processo, lê `../.git/HEAD`. Aceita HEAD destacado ou segue `ref: ...` dentro do gitdir; em worktrees, também consulta o `commondir`. Se `.git` for ficheiro de worktree, segue o caminho `gitdir: ...`.
4. Cada candidato tem de ser uma cadeia hexadecimal válida de 7 a 64 caracteres; caso contrário tenta a alternativa seguinte. Só depois de todos falharem é usado `unknown`.

Os nomes e formatos dos env vars `MICONTROL_GIT_COMMIT`, `MICONTROL_BUILD_TIME`, `MICONTROL_BUILD_HASH` e `MICONTROL_BUILD_PROFILE` não foram alterados.

## Prova e testes

`src-tauri/build_metadata.rs` contém a resolução sem dependências e cinco testes: ref, HEAD destacado, `.git` de worktree, ref no `commondir` e ref inexistente. Por ser código de build script, `cargo test --lib` não executa estes testes. Foram executados num harness Cargo temporário que usa `build_metadata.rs` como biblioteca: 5 passaram, 0 falharam. `cargo check --lib --features face`, `cargo clippy --lib --features face -- -D warnings` e `cargo fmt --check` também passaram, usando `CARGO_TARGET_DIR=C:/Projects/miPC/wt/integration/src-tauri/target`.
