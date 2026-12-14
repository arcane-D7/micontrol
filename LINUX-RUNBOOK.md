# Runbook: porta Linux minima, trabalho autonomo

Este ficheiro e a instrucao completa para o agente da VM. Le-o do inicio ao fim antes de
comecar. Nao pedes confirmacao entre tarefas: executas, validas, committas e avancas.

## Missao

Cumprir as oito tarefas de `LINUX-BRIEF.md`, por ordem, ate todas estarem feitas e os gates
verdes. Depois escreves `linux/DONE`, committas, fazes push e paras.

## Regras duras

1. O teu trabalho vive na branch `hermes/linux-minimal`. Nunca committas noutra branch.
2. Nunca facas merge para `main`, nunca abras PR, nunca cries tag ou release.
3. Nao alteres nada em `src-tauri/`. A app Windows esta fora do ambito e tem de ficar intacta.
4. Nao alteres `.github/`, `package.json`, `pnpm-lock.yaml` nem ficheiros de CI.
5. Todo o codigo novo vive em `linux/`. Se precisares de tocar noutro sitio, para e explica.
6. Sem `unsafe`. Sem daemons. Um binario CLI.
7. Sem rede em runtime, sem telemetria. Apenas `serde`, `serde_json` e `clap` como dependencias.
8. Sem travessao U+2014 em texto, comentarios ou codigo. Usa virgula, ponto ou parenteses.
9. Se um comando pedir a tua decisao sobre arquitetura ou acesso fora do repositorio, para e
   registra a pergunta no relatorio. Nao decidas por conta propria.

## Ciclo por tarefa

Para cada tarefa, sem excecao:

1. Le o estado atual: `git status`, `linux/PROGRESS.md` se existir, e o codigo relevante.
2. Implementa a tarefa.
3. Corre os gates, todos:
   ```
   cargo fmt --check
   cargo clippy --all-targets -- -D warnings
   cargo test
   cargo build --release
   ```
4. Se um gate falhar, corrige e repete. Maximo de tres ciclos de correcao na mesma tarefa.
5. Se ao terceiro ciclo continuar vermelho, marca a tarefa como bloqueada em
   `linux/PROGRESS.md` com o erro exato, faz commit do que estiver verde, e avanca para a
   tarefa seguinte. Nao deixes a arvore quebrada.
6. Atualiza `linux/PROGRESS.md`: tarefa, estado, o que foi feito, o que falta, e o proximo passo.
7. Commit com mensagem convencional (`feat(linux): ...`, `test(linux): ...`, `fix(linux): ...`).
8. Push para `origin hermes/linux-minimal`. Se o push falhar, tenta uma vez com `git pull --rebase`
   e volta a tentar. Se continuar a falhar, registra e continua localmente.

## Condicoes de paragem

- **Sucesso**: as oito tarefas estao feitas, os quatro gates passam, existe `linux/DONE` com a
  data e um resumo, e esta tudo em `origin/hermes/linux-minimal`. Nesse momento parar.
- **Bloqueio externo** (falta de ferramenta, permissao ou decisao humana): documenta em
  `linux/PROGRESS.md` com precisao, committa o que estiver verde e continua com as tarefas que
  nao dependem do bloqueio.
- **Sem trabalho acionavel**: escreve no relatorio final o que ficou por fazer e por que razao.

Nunca pares a meio de uma tarefa por estar dificil. Nunca pecas autorizacao entre tarefas.

## Relatorio final

Quando terminares, a ultima mensagem tem de conter:

| Campo | Conteudo |
|---|---|
| Tarefas | quantas fechadas, quantas bloqueadas |
| Commits | SHAs e mensagens |
| Gates | resultado dos quatro, por tarefa |
| Testes | quantos passam, quantos ignorados e por que |
| Bloqueios | o que impede e o que precisas de um humano |
| Proximo passo | o que farias a seguir |

## Contexto tecnico que nao deves redescobrir

- O alvo real e um Xiaomi TM2424 com Panther Lake. A VM nao tem esse hardware, portanto os
  testes correm contra fixtures de sysfs, nunca contra `/sys` real.
- O driver upstream `bitland-mifs-wmi` liga-se a este portatil pelos GUIDs
  `B60BFB48-3E5B-49E4-A0E9-8CFFE1B3434B` e `46C93E13-EE9B-4262-8488-563BCA757FEF`, e expoe
  `platform_profile`, hwmon de ventoinhas e temperaturas, e LED do teclado.
- A raiz de sysfs tem de ser configuravel por `MICONTROL_SYSFS_ROOT` exatamente para os testes
  poderem correr aqui.
- O que o Linux nao expoe e o ERAM em `0xFE0B0300` nem o EC Log. Se a tentacao for acrescentar
  isso, nao acrescentes: esta fora do ambito desta vaga.
