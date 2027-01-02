---
title: "Referência da CLI"
description: "Todos os comandos do atlas, com opções, códigos de saída e saída `--json` para scripts."
source: cli.md
source_sha: "bf5072e1bd8c2d0444079871c18f69d33774f7de"
translation: machine
---

# Referência da CLI

```text
atlas <command> [options]
```

Global: `-h/--help` em todo comando, `-V/--version` no `atlas`.

Duas formas não precisam de subcomando:

```text
atlas <path>            # abre uma pasta ou arquivo no Atlas Desktop
atlas -- <cmd...>       # roda um comando como serviço da stack desta pasta
```

### `atlas <path>`

`atlas .`, `atlas ~/code/api`, `atlas src/main.rs`. O caminho abre no Atlas Desktop: uma pasta abre como projeto, e um arquivo abre o **projeto do arquivo** (a pasta mais próxima com um `atlas.yaml`, senão a mais próxima com `.git` ou com um `package.json` / `Cargo.toml` / `pyproject.toml` / `go.mod`, senão a própria pasta do arquivo) e depois o arquivo no editor. Uma pasta sem `.git`, `atlas.yaml` ou manifesto abre como [pasta simples](desktop.md#pastas-simples) (explorador e editor, sem serviços). Um arquivo de texto sem projeto acima dele, como `atlas ~/Downloads/notes.md`, abre no [editor leve](desktop.md#abrir-um-arquivo-avulso) do desktop e não adiciona nenhum projeto. Não é preciso ter um `atlas.yaml`. Se o Atlas Desktop está rodando, o caminho vai para ele; senão o app é iniciado com o caminho e o abre na inicialização (instale-o antes com `atlas app`).

**Um subcomando sempre vence.** `atlas dev` roda o subcomando mesmo quando existe uma pasta chamada `dev`; abra essa pasta com `atlas ./dev`. Qualquer outra primeira palavra é um caminho só se for `.`, `..`, tiver um separador de caminho ou existir no disco; caso contrário é um erro de digitação e falha como sempre falhou (`atlas devv` → `erro: unrecognized subcommand 'devv'` + `dica: a similar subcommand exists: 'dev'`, saída `2`). O `atlas` sozinho imprime a ajuda.

### `atlas -- <cmd...>`

```text
atlas -- bun dev
atlas -- node -e "require('http').createServer((q,s)=>s.end('ok')).listen(4123)"
```

Roda o comando como um **serviço ad-hoc** da stack da pasta atual (sua [raiz do projeto](#atlas-path)): supervisionado como qualquer serviço (logs em `.logs/<name>.log`, sondagem de porta quando o comando cita uma com `--port N`, `PORT=N` ou `.listen(N)`, reiniciar e parar pela TUI, pelo Desktop e pelo MCP). Ele **não** é salvo no `atlas.yaml`. O nome vem do comando (`bun dev` → `bun-dev`; flags e código entre aspas ficam de fora; um nome já usado ganha `-2`, `-3`…). Um argumento é tratado como linha de comando pronta (`atlas -- "bun dev"`); vários são escapados para o shell da plataforma (`cmd.exe` no Windows). Se um runner em segundo plano já é dono da raiz, o serviço é adicionado a ele na hora; se nada está rodando, a stack é iniciada em segundo plano (como `atlas dev --detach`) com o serviço ad-hoc incluído. Se uma TUI é dona da raiz (ela não aceita serviços na hora), o comando falha e avisa: rode `atlas dev stop` e depois o comando de novo. Uma TUI conectada a um runner mostra os serviços ad-hoc que já existiam quando ela se conectou.

| Comando | Para quê |
|---|---|
| [`work`](#atlas-work) | ver quem faz o quê, começar, verificar e integrar uma mudança |
| [`dev`](#atlas-dev) | rodar este projeto: serviços, logs, endereços (`status`, `stop`, `url`, `share`, `proxy`) |
| [`deploy`](deploy.md) | publicar uma versão em um servidor, com caminho de volta |
| [`chat`](#atlas-chat) | falar com os agentes dos seus projetos |
| [`agent`](#atlas-agent) | os agentes de código deste computador: ajudantes, e mensagens entre eles |
| [`channel`](#atlas-channel) | uma conversa com vários agentes |
| [`term`](#atlas-term) | ver e controlar os terminais deles |
| [`crew`](#atlas-crew) | agentes que moram em um servidor |
| [`setup`](#atlas-setup) | conectar Claude Code, Codex, OpenCode ou omp ao Atlas |
| [`app`](#atlas-app) | abrir o Atlas, o navegador dele, um arquivo ou um diff |
| [`machine`](#atlas-machine) | com o que o computador está ocupado: jobs pesados, memória, disco |
| [`update`](#atlas-update) (alias `up`) | atualizar o Atlas |
| [`doctor`](#atlas-doctor) | achar o que há de errado e como resolver |
| [`init`](#atlas-init) | adicionar o Atlas a esta pasta |
| [`config`](#atlas-config) | validar ou explicar o `atlas.yaml`, mudar o idioma |

`atlas help --json` imprime todos os comandos e opções para um agente: grupos, argumentos, padrões, valores, códigos de saída, se muda algo e se tem `--json` e `--dry-run`. Um grupo digitado sozinho faz o mais útil dele (`atlas work` é `atlas work status`). Comandos que o `--help` não lista: [`mcp`](#atlas-mcp), [`hostd`](#atlas-hostd-hidden), [`install`](#atlas-install-hidden), [`skills`](#atlas-skills), [`version`](#atlas-version), [`uninstall`](#atlas-uninstall), [`link` / `unlink`](#atlas-link--unlink).

As grafias das versões anteriores continuam funcionando: `run` é `work run`, `wt` é `work` (`create` é `new`, `rm` é `done`), `heavy` é `machine queue`, `cache` é `machine cache`, `proxy`, `url`, `share` e `down` ficam em `dev` (`down` é `dev stop`), `desktop` é `app`, `browser` e `file` ficam em `app`. Uma palavra errada é respondida com o comando que se quis dizer.

Em qualquer comando, exceto `update` e `mcp`, o Atlas procura uma nova versão em segundo plano (com `curl`, sem chamadas à API do GitHub; para o [canal de versões](#atlas-update) que você segue; no máximo a cada 6 horas, em cache em `~/.atlas/.update_check` junto com o canal para o qual foi calculado, então trocar de canal descarta o cache; sessões longas do `atlas dev` continuam verificando). Só uma versão *mais nova* é anunciada, nunca um downgrade. Quando existe uma versão mais nova:

- **Antes de a TUI iniciar** (só no `atlas dev`, veja [Prompt de atualização](#prompt-de-atualização-atlas-dev)) o Atlas pergunta se deve atualizar agora;
- **Dentro de uma TUI em execução** um modal pergunta `O Atlas v<new> está disponível. Atualizar ao sair?` (Enter = sim, Esc = agora não; uma vez por versão por sessão). Aceitar mostra `⬆ ao sair` na linha da marca na barra lateral; depois que a TUI sai, os serviços são parados e o terminal é restaurado, o Atlas roda a atualização e imprime o resultado (ele não reinicia). Conectado a um runner (`atlas dev` contra um `--detach`), o runner mantém a versão antiga até `atlas dev stop && atlas dev --detach`. Um `⬆` verde simples marca uma atualização disponível que você não aceitou;
- depois que o comando termina (inclusive quando você sai da TUI sem aceitar), se o stderr é um terminal, um banner é impresso:

```text
────────────────────────────────────────────────
 ⬆ Update available
 atlas v0.3.27 → v0.3.28   Run: atlas update
────────────────────────────────────────────────
```

Erros são impressos como `erro: <message>` (mais linhas `causado por:`) e saem com `1`.

## `atlas work`

A vida de uma mudança: ver (`status`, `affected`), começar (`new`, `path`), durante (`run`, `save`, `check`), entregar (`land`, `done`) e arrumar (`restore`, `clean`). `atlas work` sozinho é `atlas work status`.

### `atlas work status`

```text
atlas work status [--all] [--json]
```

O que está acontecendo no repositório da pasta atual, uma linha por worktree do git e por pull request aberto sem worktree. Cada linha diz quem detém a worktree (a sessão de agente, a pessoa ou o Atlas da trava) e se está lá, o que os agentes dentro dela estão fazendo, os arquivos sem commit e os commits sem push, quanto está atrás da branch base, o pull request e o CI dele, **quem mais altera os mesmos arquivos** e **um próximo comando**. Linhas marcadas com `!` precisam de uma pessoa: são suas, ou quem as detinha sumiu.

A tabela cabe numa tela, em grupos: **a sua worktree** por inteiro; **em andamento** (tem alguém lá), uma linha cada, com um aviso quando quem está lá daria conflito ou tem o mesmo arquivo sem commit; **precisa de você**, no máximo oito; depois quantas estão **paradas** (ninguém para agir nelas, ou sem mudança há 7 dias e nada só neste disco) e quantas **podem ser removidas**. Uma branch cujo commit está contido num pull request já integrado à branch base (um lote, um squash com outro nome) já entrou. Uma linha limpa em que você pode agir mostra a prova que o `atlas work check` deixou da árvore dela (`proof` no JSON): enviada e sem pull request, o próximo comando é `atlas work land` com prova e `atlas work check` sem. `--all` imprime todas as linhas por inteiro; `--json` sempre traz todas, com `group` e `last_activity`. (`atlas dev --status` é outra coisa: a stack em execução.)

- **Mesmos arquivos.** Só entre worktrees com alguém ou mexidas nos últimos 7 dias, e ainda não integradas. Aquelas cujas mudanças (commits desde o merge base, mais arquivos sem commit) compartilham um arquivo citam uma à outra. O `git merge-tree` então testa se os dois commits conflitariam, sem tocar em nenhuma pasta; arquivos sem commit aparecem como não testados.
- **Lido ao vivo.** Só o que dois commits dizem um do outro (nunca muda) fica em cache, pelos ids, em `.git/atlas-status-cache.json`. As fontes: git, processos, hostd (quando está rodando; ele nunca é iniciado), GitHub pelo `gh`, a fila pesada, o disco e os serviços com falha do `atlas dev`. Uma fonte que não pode ser lida é listada (`missing` no JSON) e o resto aparece mesmo assim. O git não faz fetch: o "atrás" é o do seu último fetch.
- **Código de saída** `0`, a não ser que o próprio repositório não possa ser lido (`1`, `{ok: false, code: "status.no_repository", ...}`).
- **`--json`** imprime um documento com chaves estáveis, `{ok, base, rows[], machine, missing[]}`; cada linha tem `next`, `why`, `why_code` e `needs_person`. A ferramenta MCP [`atlas_work_status`](mcp.md#atlas_work_status) devolve o mesmo documento.

Uma sessão de agente que começa numa worktree com mudanças é avisada, em no máximo cinco linhas, sobre até três worktrees (com alguém, ou mexidas no último dia) que alteram arquivos nas mesmas pastas. Ela tem 300 ms para isso e não diz nada se não terminar a tempo.

### `atlas work affected`

```
atlas work affected [--base <ref>] [--json]
```

O que a mudança afeta: a mesma resposta da ferramenta MCP [`atlas_affected`](mcp.md#atlas_affected).

### `atlas work new` to `clean`

```text
atlas work new <name> [--from REF] [--open [--agent omp|claude|codex|blank] [--prompt TEXT]] [--dry-run]
atlas work ls
atlas work path <name>
atlas work save [<name>] [--local] [--dry-run]
atlas work done <name> [--dry-run]
atlas work restore <name> [--dry-run]
atlas work clean [--apply] [--idle HOURS]
atlas work adopt [--dry-run] [--dead-sessions]
atlas work set <id> [--name N] [--comment C] [--unread true|false]
atlas work current [PATH]
atlas work tidy [--apply] [--projects]
atlas work untidy
atlas work seed --from <checkout> --to <worktree>
```

Todos aceitam `--json`; de `new` a `adopt` também aceitam `--repo <caminho|nome|id>` (padrão: o repositório da pasta atual). Só `set`, `current` e `new --open` precisam do Atlas Desktop.

O `new` cria uma worktree pronta para trabalhar e imprime o caminho dela: a branch, `worktree.shared`, `worktree.seed`, o próximo offset de portas livre e `worktree.setup`. Ele usa todos os núcleos no checkout e só faz fetch de `origin` quando o último tem mais de 5 minutos (a resposta diz a idade). **O `wt new` roda a instalação do projeto.** Sem `worktree.setup`, ele roda `bun install --frozen-lockfile` ou `pnpm install --frozen-lockfile` (o `restore` também) em cada pasta com lockfile rastreado onde outro checkout tem `node_modules`, todas ao mesmo tempo, quando o gerenciador tem armazenamento compartilhado (pnpm, o global store do Bun); scripts de ciclo de vida e um `.npmrc` do repositório valem como no seu próprio checkout. Uma instalação que falha aparece na resposta (`setup: {ok, folders, message}`) e a worktree continua. Sem armazenamento compartilhado (npm, yarn), o `node_modules` é clonado. Um `setup` declarado roda sozinho. `target/` é clonado do checkout com o build mais recente. Rodar de novo responde com a mesma (e a termina, se uma execução anterior falhou). Um `<name>` com `/`, ou de uma branch existente, é a branch; qualquer outro recebe o seu prefixo de branch. A worktree é bloqueada para quem chamou: `owner=session:<id>` para uma sessão de agente (omp, Claude Code, Codex), `human:<usuário>` para uma pessoa. O banco de dados não é isolado: todas as worktrees usam o mesmo.

`<name>` é uma branch ou o nome da pasta de uma worktree. `ls` e `path` leem o git, então worktrees que o Atlas não criou também aparecem.

O `save` envia o trabalho sem commit, inclusive arquivos não rastreados, para `refs/heads/backup/<branch>` no remoto `origin` por um índice temporário: HEAD, o índice e os arquivos não se movem. Arquivos que são segredos pelo nome e que o git não tem são nomeados e nunca enviados: `.env*`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.keystore`, `*.jks`, `id_rsa*`, `id_ed25519*`, `id_ecdsa*` (menos `.pub`), `.npmrc`, `.netrc`, `.pypirc`, `credentials*.json`, `service-account*.json`. Qualquer outro arquivo não rastreado vai junto, então em um repositório público confira antes, ou use `--local`: a ref fica neste disco. O mesmo vale sem remoto, e a resposta diz isso.

O `done` remove uma worktree só com prova, nesta ordem: está limpa e o HEAD está em um pull request mesclado (o dela, ou um lote que a contém) ou no remoto; o conteúdo dela já está na base; ou um `save` guarda a mesma árvore. Ele recusa um pull request aberto (visto pelo `gh`, quando existe), um segredo que só existe ali (a lista acima), um processo dentro, o bloqueio de outra pessoa e outra worktree dentro. A branch continua. Arquivos ignorados que nenhum comando recria são movidos para `~/.atlas/work/<repo>/removed/` por 14 dias, e o `restore` os traz de volta junto com o resto. Só `node_modules`, `target`, `.svelte-kit`, `.astro`, `.turbo`, `__pycache__`, `.dart_tool` e pastas com `CACHEDIR.TAG` são apagados como saída de build; `dist` ou `.wrangler` são guardados como qualquer outro. Um `done` morto no meio é desfeito pelo `restore` ou pelo próximo `done`. Em um clone que nunca teve a worktree, o `restore` usa o `save`.

O `gc` lista, pelo nome, o que pode ser removido e por quê, o que libera espaço e quanto (blocos compartilhados com um clone não contam), e conta por motivo o que fica; o `--apply` executa, avisando cada uma conforme acontece: worktrees cujo trabalho já chegou na base passam pelo `done`; as em que ninguém trabalhou por 24 horas (`--idle HOURS`) perdem só `node_modules` e pastas marcadas com `CACHEDIR.TAG`. O `adopt` move para a pasta padrão as worktrees criadas em outro lugar.

Uma recusa sai com 1; com `--json` ela é `{"ok": false, "code": "wt.dirty", "message": "...", "next": "atlas work save x"}`.

O `seed` clona o `target/` de um checkout para outro, com copy-on-write, sem os builds do código dele ([Seed de diretórios](configuration.md#seed-de-diretórios)). Ele imprime JSON (`seeded`, `skipped`, `ms`).

O `tidy` mantém a lista de projetos e worktrees fiel ao git e ao disco. Sem `--apply` ele só mostra o que faria, e só altera os registros do Atlas: nenhuma pasta, branch ou worktree do git é apagada. Uma worktree sai quando o repositório dela responde, o git não a lista mais (ou a lista como prunable) e a pasta sumiu. Volumes desmontados, pastas sem permissão de leitura, worktrees travadas e checkouts SSH são mantidos (a CLI não consulta hosts SSH; o Atlas Desktop consulta). Worktrees listadas sob um projeto de subpasta passam para o projeto da raiz do repositório. `--projects` também remove projetos cuja pasta sumiu com certeza. `untidy` desfaz a última execução aplicada.

**Para onde vão.** O `new` (e o celular) coloca a worktree em `~/.atlas/worktrees/<repo>/<name>`, ou na pasta de Configurações → Workspaces. Um segundo repositório com o mesmo nome de pasta ganha `<repo>-<id>`, um nome ocupado ganha `-2` e um volume com menos de 1 GB livre é recusado.

**Bloqueios.** O Atlas Desktop e o celular criam worktrees bloqueadas como `owner=app:atlas <nome>`, e o `new` as bloqueia para quem chamou, então um `git worktree remove --force` feito por qualquer outra pessoa é recusado pelo git. O `done` de uma pessoa também solta o bloqueio do próprio Atlas; o de um agente não. Ninguém remove uma worktree bloqueada por outra pessoa: quem mantém o bloqueio o solta com `git worktree unlock`. Worktrees criadas antes de o Atlas bloquear as suas não têm bloqueio e continuam funcionando; nada é migrado. As árvores de tarefa do Crew no clone de um crewmate são do hostd e não são bloqueadas.

### `atlas work run --heavy`

```text
atlas work run --heavy [--label <NAME>] [--no-nice] -- <cmd...>
atlas work run --heavy --detach [--json] [--owner-pid <PID>] [--label <NAME>] -- <cmd...>
atlas machine queue wait <ID> [--timeout <SECONDS>] [--json]
atlas machine queue status [--json]
atlas machine queue check [--json] -- '<command line>'
```

Rode um comando pesado (um build, uma suíte de testes, um benchmark) pela **fila de toda a máquina**: todo projeto, worktree, agente e shell da máquina a compartilha, então cinco agentes iniciando suas suítes ao mesmo tempo nunca levam a carga ou a memória além do limite. No máximo N jobs rodam ao mesmo tempo (padrão `min(cores / 2, GB of memory / 8)`, no mínimo 1); os demais esperam por ordem de chegada (ninguém fura a fila) e começam no instante em que um slot libera. O comando roda como filho, com o seu stdin/stdout/stderr, sob `nice -n 10` no Unix (`--no-nice` mantém a prioridade dele), e o código de saída dele é o do `atlas run` (`128 + signal` quando um sinal o encerrou). Ctrl-C/SIGTERM enquanto está na fila tira o job da fila (saída `130`, o comando nunca roda); enquanto roda, o sinal é repassado ao comando. Uma única palavra é uma linha de comando de shell (`atlas work run --heavy -- "bun run check && bun test"`), várias formam um argv.

- **Slots:** `ATLAS_HEAVY_SLOTS` (inteiro positivo), senão `heavy.slots` em `~/.atlas/config.json` (`{"heavy": {"slots": 3}}`), senão `min(cores / 2, memory in GB / 8)`, no mínimo 1: 12 cores e 24 GB dão 3 slots, 16 GB dão 2, 8 GB dão 1 (um build a frio de um workspace grande chega perto de 8 GB, então a memória, e não só os cores, limita quantos rodam juntos).
- **Gate de carga:** um job só espera por carga enquanto outro job da fila está em execução, e nunca quando nenhum está: o gate só escalona os jobs pesados. Esperar não tiraria a carga que a fila não iniciou. Ao lado de jobs em execução, o próximo da vez espera até que a carga fique abaixo de `ATLAS_HEAVY_MAXLOAD` (padrão: `0.75 * cores`; `0` desliga o gate) mais a cota de cores de cada job em execução, por no máximo `ATLAS_HEAVY_WAIT` segundos (padrão 120), e depois roda mesmo assim, com um aviso. A carga é a menor entre as médias de 1 e de 5 minutos, então um build que já terminou não segura ninguém. Um job retido por um gate não ocupa slot e mantém a vez. O Windows não tem load average, então o gate fica desligado lá.
- **Gate de memória:** ele também espera enquanto menos de `ATLAS_HEAVY_MINMEM` por cento da memória está livre (padrão `20`; `0` desliga o gate; também `heavy.min_mem_pct` em `~/.atlas/config.json`, e o ambiente vence). A memória livre é `kern.memorystatus_level` no macOS (o número de pressão do próprio kernel), `MemAvailable / MemTotal` no Linux e `GlobalMemoryStatusEx` no Windows; uma máquina que não sabe informar fica sem gate de memória. Um job retido pela memória avisa e espera o tempo que for preciso (Ctrl-C encerra a espera): ele nunca começa com pouca memória, que foi como duas suítes de teste travaram um Mac de 24 GB. Só o gate de carga desiste depois de `ATLAS_HEAVY_WAIT` segundos. A memória é verificada antes da carga: uma máquina cheia congela, uma ocupada só fica mais lenta.
- **Pressão de memória e picos:** o gate de memória também retém um job enquanto o sistema informa pressão (no macOS `kern.memorystatus_vm_pressure_level`, no Linux `/proc/pressure/memory`, no Windows o commit em relação ao limite), enquanto o swap cresce mais de 256 MB por minuto (swap antigo que não cresce não retém ninguém; o Windows não tem leitura de swap) e enquanto o pico esperado dele não cabe na memória disponível, descontado o que os jobs em execução ainda podem usar. De um job que rodaria sozinho nunca se exige mais que a metade da máquina (um terço quando não tem histórico), para ele não esperar por memória que a máquina nunca vai liberar. O pico é a maior memória que a árvore de processos tomou nas execuções recentes do mesmo label; sem histórico, 8 GB. No Windows ele não é medido e essa verificação fica desligada. `ATLAS_HEAVY_MINMEM=0` desliga o gate de memória inteiro. `atlas machine queue status` (`--json`: `hold`, `held_since`, `owner_alive`, `pressure`) diz qual gate retém o job, com os números, desde quando, e se o processo que o enviou ainda existe; um sinal que não pode ser lido é `null` e não retém nada.
- **Jobs abandonados:** um job que ainda espera sai da fila quando o processo que o enviou já terminou (código `130`, ele nunca roda), então um executor de testes morto não deixa nada para trás. Ele fica quando foi preparado para sobreviver: iniciado com `nohup` ou `setsid`, posto em segundo plano por um script (`comando &`), destacado, ou digitado em um terminal. Um job que já começou roda até o fim. O Windows não distingue esses casos, então lá ele fica e o `atlas machine queue status` diz que quem o enviou já terminou.
- **Dentro de um job:** o ambiente do job tem `ATLAS_HEAVY_JOB=1` e `ATLAS_HEAVY_WORKERS` (sua parte dos núcleos, o mesmo número que o `CARGO_BUILD_JOBS` recebe, para ferramentas que recebem a quantidade de workers como flag, como `bun test --parallel=N`). Um `atlas work run --heavy` iniciado dentro de um job pesado roda na hora, na vaga do pai: um script que entra na fila sozinho, rodado por um gate que já tem uma vaga, seguraria duas vagas para um só trabalho, ou esperaria para sempre pelo próprio pai quando todas as vagas fossem desses pais.
- **Enviar e esperar separados:** `--detach` coloca o job na fila em um processo próprio e devolve o id na hora (`--json`: `{id, label, log, wait}`), então quem tem limite de tempo por chamada não perde o job. `atlas machine queue wait <id> --timeout <s>` devolve o código de saída do job quando ele terminou, ou o código `75` com o `state` (`queued`, com `position` e `eta_s`, ou `running`); chame de novo para continuar esperando, o que nunca inicia uma segunda execução. A saída fica em `log`, e os resultados são mantidos por 7 dias em `~/.atlas/heavy-results`. O job termina junto com o dono, o primeiro ancestral que não é um shell (seu agente ou seu terminal), ou `--owner-pid`: ele sai da fila, ou o grupo de processos é encerrado, e o `wait` diz `cancelled` (código `130`).
- **Limites de um agente de servidor Crew (#710):** o agente de um crewmate recebe `ATLAS_HEAVY_DEADLINE` (segundos unix: o fim do que o `wall_minutes_per_task` da tarefa ainda permite) e `ATLAS_HEAVY_MAX_RUN` (segundos que um job pode ocupar uma vaga, o `heavy_hold_minutes` do crewmate). Um job para no que vier primeiro, contado a partir do momento em que tem a vaga: SIGTERM para o comando, SIGKILL depois de 10 s, saída `124` e uma frase que nomeia o limite; um job que ainda está na fila no prazo nunca começa (saída `124`). O hostd do próprio servidor também encerra o job de um crewmate que ignore isso (veja `docs/crew.md`, "CPU, disk and heavy-job limits"). Uma execução sem essas variáveis, a sua no servidor inclusive, nunca é limitada.
- **Paralelismo do build:** o ambiente do job limita quantos workers cada ferramenta inicia, para que os jobs que rodam juntos fiquem dentro da máquina: `CARGO_BUILD_JOBS` e `UV_THREADPOOL_SIZE` (o thread pool das ferramentas de node/bun) são definidos como `max(2, cores / slots)`, a menos que você já os tenha definido, caso em que o seu valor fica. Um job sozinho em uma máquina de 2 slots ainda recebe metade dos cores para os builds; defina `CARGO_BUILD_JOBS` você mesmo para ter mais.
- **Sem estado obsoleto:** um slot é um lock de arquivo do SO em `~/.atlas/heavy/` (`ATLAS_HEAVY_DIR` o move; num [servidor da crew](crew.md) a fila é o diretório com sticky bit `/var/lib/atlas-cm/heavy`, que todo crewmate, cada um com o próprio `$HOME`, e toda outra conta do servidor usam, então N crewmates dividem uma fila e os slots dela; um registro ou lock criado por outro usuário só é lido e travado, cada usuário grava só o próprio histórico de execuções (`history-<usuário>.json`), e um obsoleto só é descartado porque o lock dele está livre, nunca pelo pid) mantido pelo processo `atlas run` em execução, então um job que é morto, cai ou perde a máquina libera o slot na hora, e o registro dele é ignorado no mesmo instante. Cada job também grava um pequeno registro JSON (pid, user, label, cwd, project, queued_at, started_at).
- `--label` dá nome ao job na fila e no histórico de ETA dele (padrão: o nome do programa). O Atlas guarda os últimos 8 tempos de execuções bem-sucedidas por label e mostra um ETA a partir da média deles.
- `atlas machine queue status` lista quem ocupa os slots e quem espera, com idades e ETAs (`--json` é o que a ferramenta [`atlas_heavy_status`](mcp.md#atlas_heavy_status) do MCP retorna).
- No `atlas.yaml`, `heavy: true` (esta versão em diante) em uma [ação](configuration.md#actions) (e `deploy.build_heavy: true` para o [`deploy.build`](deploy.md)) a faz passar pela fila. O `scripts/heavy.ts <cmd>` neste repositório é um wrapper do `atlas work run --heavy`.
- **Um agente que roda um comando pesado direto recebe a forma com fila.** Um comando de shell que roda o `command` de uma ação marcada com `heavy: true` é recusado pelo hook que o `atlas setup` instala (Claude Code, Codex e omp), com o `atlas work run --heavy --label <label> -- …` exato para rodar no lugar. Dentro de um job que tem uma vaga (`ATLAS_HEAVY_JOB`) nada muda. A comparação é palavra por palavra (as aspas não importam): uma execução com mais argumentos é mais restrita e passa, exceto pelas flags que só mudam a saída: `--json`, `--quiet`, `--verbose`, `--no-color`. Um comando que define `ATLAS_HEAVY_JOB` por conta própria é recusado: só um job que tem uma vaga a tem. `atlas machine queue check -- '<linha>'` faz a mesma pergunta: sai com `0` quando a linha pode rodar como está e com `1` quando deve entrar na fila (a forma com fila no stdout; `--json`: `{"queued": "…" | null, "refusal": "…" | null}`).

### `atlas work check`

```
atlas work check [--all] [--base <ref>] [--only <id,…>] [--resume] [--dry-run] [--json]
```

Executa as [`affected.checks`](configuration.md#checks) alcançadas pelo que mudou desde a base comum com `--base` (padrão `origin/main`, senão `main`, senão `master`), incluindo arquivos não rastreados. Verificações leves rodam ao mesmo tempo, as pesadas uma por vez na [fila pesada](#atlas-work-run---heavy), e todas rodam mesmo depois de uma falha. Uma verificação aprovada ocupa uma linha; uma que falha mostra as últimas 40 linhas, o comando que roda só ela e o caminho do log completo.

- `--all` executa todas. `--dry-run` diz quais rodariam e por quê.
- `--resume` repete só o que não passou na mesma árvore. `--only` executa as citadas e nunca comprova a árvore.
- `--json` imprime um documento no final; o progresso vai para o stderr. Uma recusa tem `ok: false`, um `code` e `next`, um comando para colar (ou null).

**A prova.** Quando passam todas as verificações que a mudança alcança, a árvore (arquivos preparados, não preparados e não rastreados) fica registrada como comprovada por 24 horas em `atlas-proofs/` no diretório git, compartilhado por todas as worktrees do clone. Uma segunda execução em uma árvore comprovada não repete nada além das verificações `volatile`. Uma falha remove a prova; uma árvore que mudou durante a execução não recebe nenhuma. Sem `affected.checks`, o `atlas work check` não executa nada e mostra um exemplo montado a partir dos arquivos do projeto.

Uma verificação acima do `budget` continua aprovada; o resultado dela traz `check.over_budget`. A lista também pode vir do [`affected.command`](configuration.md#checks).

Código de saída 0: passou. 1: uma verificação falhou (`check.failed`), não pode rodar aqui (`check.cannot_run`) ou a execução foi recusada. 2: uso incorreto.

### `atlas work land`

```
atlas work land [<branch|pr>…] [--dry-run] [--json]
atlas work land --list [--json]
```

Integra os branches ou pull requests citados, em ordem (nenhum: o branch atual). Roda uma integração por vez em cada repositório; um segundo chamador espera e diz quem está com a vez. Para cada mudança, numa worktree própria (nunca a do autor): fetch, merge da base, reescrita dos [arquivos gerados](configuration.md#land), [`atlas work check`](#atlas-work-check) no resultado e o final que [`land.how`](configuration.md#land) pedir. Só a árvore comprovada depois do merge é integrada; se a base andar nesse meio tempo, a mudança recomeça, no máximo três vezes.

Antes de enviar para a base ou fazer o merge, todos os checks do GitHub daquele head exato precisam estar concluídos e verdes (um check obrigatório que não começou conta como pendente). Um repositório sem checks precisa só da prova.

Uma mudança que para não para as outras: ela traz o código, os arquivos e o próximo comando (`land.conflict`, `land.check_failed`, `land.checks_failed`, `land.merge_refused`, …), e o código de saída é 1. Nada sobre o andamento é guardado: depois de um kill, o mesmo comando faz só o que falta. Uma verificação que falha e depois passa nos mesmos bytes aparece como `flaky`, com os dois logs. `--list` mostra o que ainda não está na base e o motivo: os branches das suas worktrees e dos pull requests abertos, com uma única pergunta ao GitHub.

No [nível estrito](configuration.md#agents) do guard, um agente sem a autorização da pessoa não faz merge (`merge`) nem push para uma base protegida (`push`): a mudança termina `ready` com `land.no_grant`. Uma mudança que altera como ela é verificada (o bloco `affected:`, ou um arquivo que o `affected.command` cita) avisa (`edits_checks`), e nesse caso a autorização não vale: uma pessoa a integra (`land.edits_checks`).

### `atlas work hold`, `release`, `claim`, `known`

```
atlas work hold "<motivo>" [--for 2h] [--json]
atlas work release [<caminho reservado|check>] [--json]
atlas work claim <caminho|glob>… [--why <texto>] [--for 1d] [--json]
atlas work known <check|teste> "<motivo>" [--issue N] [--for 30d] [--json]
```

Todo computador e pessoa com acesso de push ao `origin` vê o mesmo quadro, sem servidor: um JSON pequeno em uma ref desse remoto, `refs/atlas/board`, que só o Atlas grava. `status`, `check` e `land` o leem; sem conexão, usam a última cópia e avisam.

- `hold`: o `land` recusa em todos os clones, dizendo quem, por quê e até quando. Um agente retém por no máximo 2 h e libera o que é dele; uma pessoa libera qualquer um.
- `claim`: aparece no `status` e no aviso que um agente lê ao começar. É um aviso, nunca um bloqueio.
- `known`: um check ou teste que falha diz ao lado desde quando a falha é conhecida. Ele continua falhando.

Entradas encerradas saem na próxima gravação; o quadro guarda no máximo 200.

Num repositório que não é privado no GitHub (ou quando isso não pode ser perguntado: sem conexão, sem `gh`, outro host) o quadro não leva nome de computador, e-mail nem sessão: só o nome do git e um id aleatório.

## `atlas dev`

```text
atlas dev [SERVICE...] [--profile <NAME>]... [--no-deps] [-d, --dir <DIR>]
          [-D, --detach] [--headless] [--ci] [--timeout <SECONDS>] [--status]
```

| Flag | Padrão | Significado |
|---|---|---|
| `SERVICE...` | todos | Inicia só esses serviços mais tudo de que eles dependem de forma transitiva em `depends_on`. Veja [Selecionar serviços](#selecionar-serviços). |
| `--profile <NAME>` | nenhum | Inicia os serviços de uma entrada de [`profiles:`](configuration.md#profiles) (mais as dependências). Repetível; perfis e `SERVICE`s são unidos. |
| `--no-deps` | desligado | Com `SERVICE`/`--profile`: inicia exatamente esses, sem puxar as dependências. |
| `-d, --dir <DIR>` | `.` | Diretório do projeto (`~` é expandido). Ele não precisa de um `atlas.yaml`: sem um, o Atlas [detecta](configuration.md#sem-atlasyaml-config-detectada) os serviços em memória (a partir de `package.json`, `Cargo.toml`, `pyproject.toml`, `go.mod`) e imprime ``sem atlas.yaml: usando a config detectada (…); salve com `atlas init` ``. Nada é gravado. |
| `-D, --detach` | desligado | Inicia os serviços em um **runner em segundo plano** e retorna: o runner vira um daemon completo (sessão própria, stdin `/dev/null`, stdout/stderr em `.logs/runner.log`), mantém o lock do projeto e serve o socket de controle e o heartbeat de status como o `--headless`. Imprime `runner do atlas iniciado (pid N) · anexar: atlas dev · parar: atlas dev stop` e sai com `0` assim que o socket responde. Um `atlas.yaml` ou uma seleção com problema é reportado no seu terminal e nada é iniciado. Funciona com `SERVICE…` / `--profile` / `--no-deps`. Se um runner já está ativo, imprime `runner do atlas já está rodando (pid N) …` e sai com `0` (a seleção não é aplicada a ele); se uma TUI é dona do projeto, sai com `1`. Veja [Runtime](runtime.md#runner-e-anexar) (runner e anexar). |
| `--headless` | desligado | Sem TUI. Inicia os serviços, envia `[name ] line` para o stdout e as mudanças de estado para o stderr, e para tudo com Ctrl-C / SIGTERM / SIGHUP. Serve o [socket de controle](mcp.md#como-funciona) para que as ferramentas de controle do MCP funcionem. |
| `--ci` | desligado | Inicia tudo, espera estabilizar, imprime um relatório JSON no stdout, para tudo e sai. |
| `--timeout <SECONDS>` | `60` | Espera máxima no modo `--ci`. |
| `--status` | desligado | Imprime o estado de um `atlas dev` já em execução e sai. Só lê; não inicia nada. |

Sem `--detach`/`--headless`/`--ci`/`--status`, o `atlas dev` roda a [TUI](tui.md). **Se um runner (`--detach` ou `--headless`) já é dono do projeto, ele se conecta a esse runner** (mesmo painel, os serviços continuam rodando quando você sai; veja [TUI](tui.md#modo-anexado), modo conectado); `SERVICE…` / `--profile` são ignorados nesse caso, com um toast. Se o stdin ou o stdout não é um terminal, imprime `atlas dev needs an interactive terminal. Agents/scripts: use 'atlas dev status' or 'atlas dev --ci'.` e sai com **2**.

Precedência quando as flags são combinadas: `--status`, depois `--detach`, depois `--ci`, depois `--headless`.

### Selecionar serviços

```text
atlas dev web                      # web + tudo de que web depende (ex.: api, database)
atlas dev web worker               # união dos dois, mais as dependências deles
atlas dev --profile backend        # membros de profiles.backend, mais as dependências
atlas dev --profile backend --profile front   # união de dois perfis
atlas dev api --no-deps            # só o api; as dependências NÃO são iniciadas
```

- A seleção é formada pelos serviços citados (e pelos membros dos perfis) mais o `depends_on` **transitivo** deles. Serviços de infra (sem comando, com sondagem de porta, como o `database`) entram só quando um serviço selecionado depende deles; um de que nada selecionado depende fica desligado. Sem `SERVICE` e sem `--profile`, tudo inicia como antes. Quando `infra:` (docker compose) está configurado mas nenhum serviço sem comando está modelado no `atlas.yaml`, o Atlas não sabe quem precisa dele, então o `docker compose up -d` continua rodando (comportamento antigo).
- Serviços fora da seleção aparecem na barra lateral como `⊘ … off` (estado `disabled`), **não são iniciados no boot** e podem ser iniciados à mão pelo menu do serviço (`m`), pela paleta de comandos ou pelo `atlas_start_service` do MCP (um início manual não espera o `depends_on`, como em [`autostart: false`](configuration.md#services)). Depois de iniciados, fazem parte da execução como qualquer outro serviço.
- A validação acontece antes de qualquer coisa iniciar (saída `1`, nada é tocado): um nome de serviço ou perfil desconhecido falha com `unknown service 'wev' (did you mean 'web'?); available: …`; `--no-deps` sem um `SERVICE`/`--profile` é um erro. Um perfil que lista um serviço desconhecido é um erro de configuração (`atlas config check`).
- Funciona na TUI, no `--headless` e no `--ci`. O `--ci` só avalia os serviços selecionados: os outros aparecem como `"state": "disabled", "off": true` e nunca fazem a execução falhar.
- O `--status`, o arquivo de status e o `atlas_status` do MCP marcam esses serviços: `STATE` mostra `off`, o arquivo de status tem `"deselected": true`, as linhas do MCP têm `"off": true`. O `atlas_wait_ready` sem serviço ignora os serviços `disabled`, então espera só pela seleção.

### `--status`

```text
$ atlas dev --status
atlas dev running (pid 4242, updated 1s ago)
mode: runner · 1 attached
SERVICE              STATE     PORT   HEALTH
api                  running   3001   http://localhost:3001/health
web                  starting  3002   -
worker               off       -      -
tunnel               running   54320  prod-db -> localhost:5432
```

`mode:` diz quem é dono da execução: `runner` (`--detach` ou `--headless`; mostra quantos clientes TUI estão conectados) ou `tui` (um terminal TUI é dono e não aceita conexões). `off` marca um serviço deixado de fora desta execução por `SERVICE…` / `--profile` (veja [Selecionar serviços](#selecionar-serviços)).

A linha `tunnel` aparece só enquanto existe um [túnel SSH](configuration.md#tunnel): `STATE` é o estado dele, `PORT` a porta local, depois `<ssh_host> -> <remote_host>:<remote_port>`.

| Saída | Significado |
|---|---|
| `0` | um `atlas dev` ativo é dono deste projeto (arquivo de status recente, pid vivo) |
| `3` | não está rodando; imprime `atlas dev not running (<reason>)`, por exemplo `no status file`, `process 123 is not alive`, `status is stale (last heartbeat 500s ago)` |

Um arquivo de status fica obsoleto após 120 s sem heartbeat (o Atlas o atualiza cerca de uma vez por segundo). Nomes de estado: `starting`, `running`, `failed`, `stopped`, `disabled`, `suspended`.

### `--ci`

Inicia todos os serviços selecionados (tudo, a menos que `SERVICE…` / `--profile` restrinja; infra primeiro, depois os serviços de app na ordem das dependências), espera pelo menos 10 s e até que nada esteja em `starting`, nenhum gate de dependência ou reinício esteja pendente e os serviços de app tenham sido iniciados, ou até o `--timeout` expirar. Depois imprime:

```json
{
  "ok": true,
  "services": [
    { "name": "database", "state": "running", "port": 5432 },
    { "name": "migrate",  "state": "stopped", "port": null, "completed": true },
    { "name": "api",      "state": "running", "port": 3001 },
    { "name": "web",      "state": "failed",  "port": 3002, "reason": "dependency api failed" }
  ]
}
```

`ok` é `true` quando todo serviço está `running`, `stopped` ou `disabled`. Serviços deixados de fora por `SERVICE…` / `--profile` aparecem como `{ "name": "worker", "state": "disabled", "port": null, "off": true }` e nunca afetam o `ok`. Um serviço que sai com código diferente de zero, desistiu de reiniciar ou cuja dependência falhou fica `failed` (com `reason`) e deixa o `ok` falso. Um `oneshot` que saiu com `0` fica `stopped` com `"completed": true` e conta como OK. O progresso vai para o stderr.

| Saída | Significado |
|---|---|
| `0` | `ok: true` |
| `1` | `ok: false`, erro de configuração, ou outro atlas já é dono do projeto |
| `130` | interrompido por Ctrl-C / SIGTERM / SIGHUP (os serviços são parados antes) |

O `--ci` não serve o socket de controle. Tanto o `--ci` quanto o `--headless` rodam o `pre_command` antes de iniciar os serviços (veja [pre_command](configuration.md#pre_command)).

`ATLAS_CI_MIN_WAIT_SECS=<n>` substitui a espera mínima de 10 s (um número de segundos; qualquer outra coisa mantém 10). As suítes de teste do próprio Atlas o definem baixo para serviços que nunca morrem; um pipeline que quer pegar um serviço morrendo logo depois de iniciar deve deixá-lo como está.

### Uma instância por projeto

`--ci`, `--headless` e `--detach` usam o mesmo lock de instância única da TUI. Se outro `atlas dev` já roda nesse diretório, `--ci` e `--headless` imprimem ``O `atlas dev` já está rodando (pid N). Veja o estado com `atlas dev --status`.`` e saem com `1`, sem tocar em nenhum processo. A TUI simples **se conecta** a um runner, e só quando quem detém o lock é outra TUI (à qual não dá para se conectar) ela pergunta `Encerrar o processo e reiniciar? [s/N]`; veja [Runtime](runtime.md#singleton-e-o-socket-de-controle) (instância única e socket de controle).

### Prompt de atualização (`atlas dev`)

Antes de a TUI assumir o terminal, o `atlas dev` simples oferece uma atualização pendente:

```text
╭──────────────────────────────────────────────────────────────────────╮
│ ⬆ Atlas update available: v0.4.1 → v0.5.0                            │
│ Changelog: https://github.com/codeatlasdev/atlas/releases/tag/v0.5.0 │
╰──────────────────────────────────────────────────────────────────────╯
Update now? [Y/n]
```

- A versão mais nova vem do cache (`~/.atlas/.update_check`) quando ele tem menos de 6 horas; caso contrário o Atlas consulta ao vivo com um timeout rígido de **2 s** e volta em silêncio para o cache em caso de timeout ou erro. Ele nunca atrasa a inicialização além disso.
- **Enter / `s`** roda a mesma lógica do [`atlas update`](#atlas-update) e depois reexecuta o novo binário com exatamente os mesmos argumentos, então o `atlas dev …` continua na nova versão. Se a atualização falha, o erro é impresso e o Atlas pergunta `Continuar com a v<current>? [S/n]`.
- **`n`** continua com a versão atual e silencia essa versão por **24 horas** (salvo no cache; caches antigos sem o campo ainda carregam).
- Nunca é perguntado com `--status`, `--ci`, `--headless`, `--detach` ou no runner, quando o stdin/stdout não é um terminal, ou com `ATLAS_NO_UPDATE_PROMPT=1`. Em um build linkado ou de debug (`atlas link`), o Atlas só imprime uma dica de uma linha e nunca substitui o binário.

### `atlas dev stop`

```text
atlas dev stop [-d, --dir <DIR>]
```

Para o atlas que é dono do projeto: pede a ele pelo socket de controle que pare todos os serviços e saia (o mesmo caminho gracioso do Ctrl-C: árvores de tarefas inteiras, sem `docker compose down`, com a política de saída do túnel aplicada) e depois espera até **15 s** para ele sumir. Funciona com um runner em segundo plano, uma execução `--headless` e uma TUI de terminal.

| Saída | Código |
|---|---|
| `atlas parado (pid N)` | `0` |
| `o atlas não está rodando` | `0` (nada a fazer) |
| `o atlas (pid N) ainda está parando após 15s; confira: atlas dev --status` | `1` |

### `atlas dev url`

```text
atlas dev url <service> [--json] [--running] [-d, --dir <DIR>]
```

Mostra onde um serviço responde, e nada mais, para scripts usarem: `open $(atlas dev url web)`, `curl "$(atlas dev url api)/health"`. Enquanto o `atlas dev` serve o projeto pelo [proxy local](#atlas-dev-proxy), é o nome do serviço (`http://api.shop.localhost:7980`), senão `http://localhost:<port>`. `--json` mostra `{service, hostname, url, port, state}` (o que a ferramenta MCP [`atlas_url`](mcp.md#atlas_url) retorna). Códigos de saída: `0` mostrou, `1` o serviço não tem porta ou (`--running`) não está rodando, `3` nenhum serviço tem esse nome (o erro lista os nomes reais).

### `atlas dev share`

```text
atlas dev share <service> [--cloudflare] [--json] [--detach] [--stop] [-d, --dir <DIR>]
```

Uma URL pública `https://….trycloudflare.com` para um serviço em execução, para um webhook, um celular fora da rede ou alguém revisar ([#882](https://github.com/codeatlasdev/atlas/issues/882)). Roda um quick tunnel do [cloudflared](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/) (sem conta) até o [proxy local](#atlas-dev-proxy), com o nome do serviço como `Host`, então o servidor de dev vê o nome que já aceita e nada reinicia. Mostra a URL (`--json`: `{service, url, provider, pid}`) e fica aberto até Ctrl-C, `atlas dev share <service> --stop`, ou até o `atlas dev` deixar de servir o serviço. `--cloudflare` nomeia o provedor (o padrão e único hoje). `--detach` deixa em segundo plano (saída em `.logs/share-<service>.log`) e retorna quando a URL é conhecida. Um serviço já compartilhado mostra o compartilhamento aberto. Os compartilhamentos abertos ficam em `.logs/.shares.json` e em `shares` no [`atlas_status`](mcp.md#atlas_status). Falha quando o `atlas dev` não serve o serviço pelo proxy, ou quando o `cloudflared` não está instalado; o erro diz o que rodar. Agentes usam [`atlas_share`](mcp.md#atlas_share), negado a menos que [`agents: { share: allow }`](configuration.md#agents).

### `atlas dev proxy`

```text
atlas dev proxy start [--lan] [--json]
atlas dev proxy status [--json]
atlas dev proxy stop
atlas dev proxy alias <NAME> <PORT> [--json]
atlas dev proxy alias <NAME> --remove
atlas dev proxy trust [--print] [--json]
```

O guia é [URLs locais](local-urls.md). Um proxy reverso por máquina serve cada serviço em execução no seu [hostname](configuration.md#hostnames): `http://api.shop.localhost` em vez de `http://localhost:20001`. O `atlas dev` o inicia sozinho quando o projeto tem um serviço com `port`, publica os nomes do projeto e os retira quando para; um runner que morre perde os nomes junto com o processo. Sem nenhuma execução usando o proxy por um minuto, ele sai sozinho (`ATLAS_PROXY_IDLE_SECS` muda a espera), e a próxima execução o inicia de novo. Os navegadores resolvem todo nome `*.localhost` para esta máquina, então nada é escrito em `/etc/hosts`.

- Ele escuta só em loopback (`127.0.0.1` e `::1`), a menos que iniciado com `--lan` (abaixo): na porta 80 quando o sistema deixa um usuário comum usá-la em loopback (Linux com `net.ipv4.ip_unprivileged_port_start` reduzido; o macOS só permite em todas as interfaces, o que o proxy só faz com `--lan`), senão na 7980, e as URLs levam essa porta (`http://api.shop.localhost:7980`). `ATLAS_PROXY_PORT` escolhe a porta. Ele nunca pede `sudo`.
- `status` lista todo nome que ele serve (`--json`: `routes: [{hostname, url, service, root, port, on_request, lan_url, alias}]`, `on_request` para um serviço que a primeira requisição inicia); `http://atlas.localhost` mostra a mesma lista no navegador (`Accept: application/json` recebe JSON).
- Toda resposta que o próprio proxy escreve é JSON com `x-atlas-proxy: 1`, um `error` estável (`not_found`, `bad_gateway`, `gateway_timeout`, `loop_detected`, `misdirected_request`, `ambiguous_name`), o host e o próximo passo, então um agente distingue "o proxy não alcançou a api" de uma resposta da própria api. Um carregamento de página do navegador (`text/html` no `Accept`) recebe o mesmo JSON como uma página legível, com os nomes servidos como links num `404`; programas continuam recebendo o JSON. Upgrades de WebSocket (HMR) passam.
- `proxy: false` no `atlas.yaml`, ou `ATLAS_PROXY=0` em uma execução, mantém o projeto nas portas puras.
- Toda requisição é respondida, faça o serviço o que fizer. Conectar leva no máximo 30 s, contando a inicialização. Um serviço que recebeu a requisição tem então 10 minutos para começar a resposta, tempo suficiente para uma compilação do zero, um breakpoint no depurador ou uma exportação demorada, antes de a requisição receber um `504 gateway_timeout` com os mesmos fatos do `502` (o tempo do seu próprio upload não conta). Só o começo da resposta é cronometrado: uma resposta em stream, server-sent events e WebSockets continuam abertos.
- O proxy usa o que a execução sabe. Uma requisição feita enquanto o serviço está `starting` (um restart, um hot reload) espera por ele, até 30 s, em vez de falhar, então uma página recarregada no meio de um restart simplesmente carrega. Quando um serviço não responde, o `502` traz o `state`, o `exit_code`, as últimas 20 linhas do log (`last_lines`) e o passo que resolve (`next`: ler os logs e reiniciar um serviço que caiu, iniciar um parado, esperar um que está iniciando).
- Um serviço com [`autostart: on_request`](configuration.md#services) é iniciado pela primeira requisição ao nome dele: o proxy pede à execução uma vez (um start é um restart, então as outras requisições do carregamento da página esperam pelo mesmo start) e a requisição recebe a resposta quando o serviço escuta. Só um serviço que a execução não iniciou (`stopped`) é iniciado assim; um que alguém parou (`disabled`) ou que caiu (`failed`) responde o `502` acima. Quando não dá para pedir à execução, o `502` diz o porquê na hora.
- Toda requisição que ele encaminha vira uma linha em `.logs/proxy-<service>.log` da checkout (`HH:MM:SS [proxy] GET /orders 500 12ms`; o caminho sem a query string, que costuma levar um token; uma geração anterior depois de 2 MB). Leia com `atlas_logs service=proxy:<service>`, ou junto com a saída do serviço.
- `alias` dá um nome nesta máquina a um backend fora de qualquer projeto: `atlas dev proxy alias storybook 6006` serve `http://storybook.localhost` e imprime essa URL (iniciando o proxy se preciso); `--json` imprime `{name, hostname, url, port}`. Rodar de novo com outra porta o move; `--remove` o retira. Um alias fica até ser removido (nenhuma execução é dona dele, então o proxy continua rodando enquanto existir um), o `status` o marca como `(alias)` (`alias: true` no `--json`), e um nome que um projeto rodando serve é recusado. Para um backend que pertence a um projeto, use [`routes:`](configuration.md#routes).
- **HTTPS.** O proxy também responde https, na 443 quando o sistema deixa um usuário comum usá-la no loopback, senão na 7943 (`ATLAS_PROXY_TLS_PORT` escolhe, `ATLAS_PROXY_TLS=0` desliga o https). Os certificados vêm de uma CA local que ele cria no primeiro uso (`~/.atlas/proxy/ca.pem`, chave `ca-key.pem` legível só por você), restrita a `localhost` para não poder assinar mais nada, com um certificado por nome emitido na primeira requisição. HTTP/2 é oferecido; WebSockets (HMR) vão por HTTP/1.1.
- `trust` faz este sistema confiar nessa CA, o único passo que precisa de você: no macOS ela entra no keychain System (`sudo security add-trusted-cert`), no Linux no bundle do sistema (`update-ca-certificates` ou `update-ca-trust`) e no banco NSS dos navegadores quando existe um, no Windows no repositório raiz do seu usuário (ele pede confirmação). Até lá as URLs continuam `http://`; depois `atlas dev url`, `atlas_status` e `${api.url}` dão `https://…`, e o carregamento de página de um navegador por http é redirecionado para https (programas sem `Upgrade-Insecure-Requests` continuam recebendo a resposta http). `--print` mostra os comandos e não roda nada. Sem terminal (um agente), não muda nada, imprime `{"needs": "trust", "command": "atlas dev proxy trust", …}` e sai com `2`. Os serviços recebem `NODE_EXTRA_CA_CERTS` apontando para a CA, então um servidor Node ou Bun consegue chamar uma URL https do Atlas (um valor que você define vence); outros runtimes precisam da CA na confiança deles.
- **Dispositivos na rede** ([#882](https://github.com/codeatlasdev/atlas/issues/882)). `atlas dev proxy start --lan` reinicia o proxy para escutar http em todas as interfaces e anuncia cada nome servido por mDNS como um único rótulo `.local`, `web.shop.localhost` → `http://web-shop.local` (mais a porta quando não é 80), então um celular no mesmo Wi-Fi abre sem digitar IP nem porta. O servidor de dev continua recebendo o nome `.localhost` como `Host` (o `.local` vai em `X-Forwarded-Host`), então uma lista de hosts permitidos que aceita `.localhost` (o padrão do Vite) aceita essas requisições também. Os nomes são anunciados enquanto um run os serve e retirados em até um segundo quando ele para; `atlas dev proxy stop` (ou a saída do proxy por inatividade) encerra o modo LAN, e o próximo proxy que o `atlas dev` iniciar volta a ser só loopback. O https fica no loopback (um celular não confia na CA local), então nomes `.local` nunca são redirecionados para https. O `status` lista o `lan_url` de cada nome (`--json`: `lan` é o endereço anunciado, `routes[].lan_url`). O anunciador é o `dns-sd` no macOS e o `avahi-publish` no Linux (`ATLAS_MDNS_BIN` o substitui); o Windows não anuncia nada, então os dispositivos usam o endereço. `ATLAS_PROXY_LAN_ADDRESS` escolhe o endereço numa máquina com várias redes. Dois hostnames que diferem só na pontuação (`web-shop.x`, `web.shop-x`) viram o mesmo nome `.local`: ele não é anunciado, e uma requisição para ele recebe `409 ambiguous_name` com os dois nomes. Qualquer um na rede alcança todos os nomes servidos enquanto o `--lan` está ligado: use em redes em que você confia.
- Um servidor de dev que faz proxy para outro serviço pelo nome define `changeOrigin: true` (Vite, webpack-dev-server); senão a requisição volta para ele mesmo e recebe `508 loop_detected`.

## `atlas deploy`

Faz o build local, envia, e deixa um driver no host fazer lock → troca → gate de saúde → rollback. Subcomandos: `rollback`, `status`, `logs`, `history`. Códigos de saída 0/1/2/3/4. Referência completa: [deploy.md](deploy.md).

## `atlas app`

`atlas app` sozinho abre o Atlas Desktop.

```text
atlas app                          # abre o Atlas.app; na primeira execução instala a versão que corresponde a esta CLI
atlas app --install [--latest]     # (re)instala: a versão desta CLI, ou a versão mais nova
atlas app --from <PATH> [--no-open]  # instala um Atlas.app local ou um Atlas-*.app.tar.gz
atlas app --status                 # caminho instalado, versão, linkado ou não
atlas app --dev                    # dentro do repositório atlas: bun run desktop:dev (hot reload)
atlas app [-y|--yes] [--appimage]  # Linux: instala o pacote da distro sem perguntar / o AppImage em vez dele
```

Instala em `/Applications/Atlas.app` (ou em `~/Applications` quando `/Applications` não é gravável). Baixa o `Atlas-<version>-<platform>.app.tar.gz` e o `.sha256` dele da versão pública do GitHub (com `curl`, sem login) e verifica o checksum. O novo bundle é copiado ao lado do antigo e só é trocado quando está completo, então um download que falha nunca quebra o app instalado. Recusa enquanto o app está linkado (`atlas link --desktop`). Guia completo: [App Desktop](desktop.md).

No Linux, uma distro que tem um pacote de versão (Arch, Debian, Ubuntu, Fedora, RHEL, openSUSE; lido de `/etc/os-release`, só x86_64) recebe esse pacote em vez do AppImage: o `atlas app` o baixa, verifica o checksum, mostra o comando de root e pergunta `[S/n]` (`sudo` em um terminal, `pkexec` sem um), e depois abre `/usr/bin/atlas-desktop`. `--yes` / `-y` pula a pergunta; `--appimage` instala o AppImage mesmo assim. Quando ninguém pode confirmar (sem terminal, sem `--yes`), a resposta é não ou o gerenciador de pacotes falha, o AppImage é instalado como antes. Detalhes: [Instalação](installation.md#instalar-o-atlas-desktop), seção sobre instalar o Atlas Desktop.

#### `atlas app --agent`

```text
atlas app --agent [--name NAME] [--scratch]   # inicia uma instância isolada, imprime o ATLAS_DEBUG_SOCK dela
atlas app --agent --stop [--name NAME]        # para uma instância, ou todas
atlas app --agent --restart --name NAME       # encerra o app dela e o inicia de novo
```

Só em builds de debug (dentro do repositório atlas ou a partir de `target/debug/atlas`). A instância tem `HOME`, diretório do hostd e socket de debug próprios em `/tmp/atlas-agent-<name>/`, sem ícone no Dock nem na bandeja, nunca toma o foco e tem a janela fora de todas as telas, então nunca aparece no seu desktop. `--restart` encerra o app como o Sair do usuário e o inicia de novo com o mesmo `HOME`, hostd e ambiente, então os terminais continuam rodando e a nova execução restaura o workspace; imprime a mesma linha de pronto. Use-o em vez de encerrar à mão, o que deixa o diretório da instância para ser recolhido. `--scratch` povoa o `HOME` dela só com as suas configurações de aparência (tema, terminal, dock, sons), nunca servidores, hosts, projetos ou tokens. A instância não faz ssh para nenhuma máquina que você não tenha citado em `ATLAS_AGENT_SSH_ALLOW`, e o `--stop` guarda os logs das últimas 5 instâncias em `/tmp/atlas-agent.logs/`. `bun run desktop:agent` o encapsula e gera o bundle quando ele não existe. Detalhes: [App Desktop](desktop.md#instâncias-de-agente-bun-run-desktopagent), seção sobre instâncias de agente.

#### `atlas app debug`

```text
atlas app debug info | state | a11y [SELECTOR] | perf [--seconds N]
atlas app debug logs [--level log|info|warn|error|debug|csp] [--since SEQ]
atlas app debug eval <JS>
atlas app debug shot [PATH] [--selector CSS | --rect x,y,w,h | --full | --window]
atlas app debug record PATH (--seconds N | --until SELECTOR) [--fps 24|30|60]
atlas app debug wait TARGET [--expr] [--timeout MS]
atlas app debug click SELECTOR | type SELECTOR TEXT [--delay MS]
```

Controla um build de **debug** em execução por `$ATLAS_DEBUG_SOCK` (padrão `~/.atlas/desktop-debug.sock`, que é o SEU app: agentes usam `atlas app --agent` e o socket dele) sem tocar no mouse nem no teclado. `eval` aceita uma expressão ou um corpo com `return` e aguarda promises. `shot` é um instantâneo da página (retina, sem permissão); `--window` é a imagem do compositor da janela inteira. `click`/`type` são eventos de DOM na webview, nunca entrada do SO. Builds de release não contêm a ponte.

### `atlas app browser`

```text
atlas app browser goto <url> [--tab T] [--worktree W] | snapshot | click @eN | fill @eN <text> | screenshot   [--json]
```

O navegador embutido. O `snapshot` lista os elementos interativos visíveis com refs (`@e1`…); as refs valem até o próximo snapshot.

### `atlas app open` and `diff`

```text
atlas app open <path> [--worktree W]
atlas app diff [--worktree W]
```

## `atlas folder`

As pastas em que uma pessoa organiza as conversas e os crewmates de um projeto (veja [Pastas do projeto](desktop.md#pastas-do-projeto)). O projeto é o do diretório atual; `--project DIR` indica outro. `--json` imprime um documento com `ok` e, numa recusa, `code` e `message`. Sai com 0 quando faz e 1 quando recusa.

```sh
atlas folder list
atlas folder create "Release" [--color blue] [--icon rocket]
atlas folder rename Release "Próxima release"
atlas folder move chat:<conversa> --to Release         # sem --to: volta para a lista
atlas folder delete Release                            # o que estava nela volta para a lista
atlas folder pin chat:<conversation>                   # aparece primeiro, também fechada (unpin desfaz)
```

## `atlas machine`

```text
atlas machine status [--json]
atlas machine why [--json]
atlas machine sessions [--json] [--suspend-idle]
atlas machine incidents [--json]
atlas machine ls [--json]
atlas machine add <user@host | code> [--json]
atlas machine share [--json]
atlas machine rename <computer> <name> [--json]
atlas machine remove <computer> [--json]
```

Por que o computador está lento? Todos funcionam sem `atlas dev`.

- `status`: núcleos, carga, memória livre, disco e a fila de jobs pesados, sob uma frase que diz o que está faltando: memória (o sistema informa pressão, ou há menos de 10% livre) ou processador (carga acima do número de núcleos). A fila de jobs pesados começa a esperar antes disso.
- `sessions`: o que o host de terminais mantém rodando (`running_list`), do mais pesado ao mais leve: cada terminal e engine de conversa com projeto, estado, memória e CPU de tudo o que iniciou, e idade. `--suspend-idle` encerra as engines das conversas em repouso (`chat_suspend`); cada uma retoma a sessão na próxima mensagem. Encerre uma com `atlas term kill <id>` ou `atlas chat stop <conversation>`. Não inicia nenhum host.
- `why`: CPU e memória agrupadas por **dono**: sessão de agente, projeto e o que ele roda (agente, testes, build, servidor de desenvolvimento, navegador). Dono é o que o Atlas registrou para os processos que ele iniciou (terminais, serviços, instâncias de agente), inclusive depois que eles se desligam do pai. O próprio Atlas (o app, os processos em segundo plano e as visualizações web) aparece como `Atlas`. Todo o resto aparece como `fora do Atlas`, por aplicativo (visualizações web e outros auxiliares contam para o app para o qual trabalham), então os grupos somam a máquina inteira; os aplicativos mais leves são somados como `other`. Um agente de código iniciado fora do Atlas é uma linha por árvore de processos (com o pid e o que ele abriu), com o nome do projeto do diretório de trabalho. Um dono ou projeto lido de uma linha de comando, e não de um registro, é marcado como `suspeita`.

- `why` também lista **testes e builds rodando sem vaga** na fila pesada (`outside_queue[]` no `--json`): cargo, `bun test`, vitest, jest, pytest, playwright, tsc, svelte-check, builds do vite e do astro, go, flutter, gradle e xcodebuild, o processo mais alto de cada um com o que ele iniciou. Cada linha traz o projeto, há quanto tempo roda, CPU e memória, o comando pela fila e a linha de action para o `atlas.yaml` desse projeto. O que um job com vaga iniciou não conta como fora, nem o que um servidor de linguagem roda.

- `incidents`: as últimas vezes em que o computador ficou sem memória, da mais recente para a mais antiga. No macOS lê os relatórios `JetsamEvent` do sistema (os programas que seguravam a memória naquele momento e quantos processos foram encerrados); no Linux, os processos que o kernel matou por falta de memória, do journal. Nenhum dos dois relatórios diz o comando nem a sessão, por isso o `atlas hostd` mantém um gravador de voo: enquanto há uma sessão viva, ele anota os maiores donos (sessão, projeto, nomes dos programas, CPU e memória; nunca uma linha de comando nem o ambiente) a cada 30 s, ou a cada 10 s sob pressão, guardando 30 minutos em `~/.atlas/machine/`. Quando a pressão fica crítica ou o sistema grava um novo relatório de falta de memória, a janela anterior a esse momento é guardada (os últimos 5 incidentes) e o `incidents` mostra quem segurava a memória. No Windows o sistema não grava esse relatório, então só a pressão dá início a um.

`--json` tem chaves estáveis (`pressure` é `ok`, `warn` ou `critical` como o sistema informa; `swap_used_bytes` é `null` no Windows) e `why --json` é o que a ferramenta MCP [`atlas_machine_why`](mcp.md#atlas_machine_why) devolve.

### Seus computadores

Vários computadores seus funcionam como um só. Um computador é o host do Atlas dele: um id e um nome, alcançado direto (criptografado, através de NAT) ou por SSH.

- `add <user@host>`: instala o Atlas lá se faltar (o release desta versão, conferido pelo checksum), libera este computador e guarda as duas rotas. `add <código>` recebe o que `share` mostra no outro computador: dez caracteres como `K7QF2-M9XTP` (maiúsculas e traço não importam), ou o link longo.
- `share`: mostra um código de uso único, válido por 10 minutos, e pede o seu sim para o computador que o usar. Ele dá acesso total a este computador, por isso só uma pessoa em um terminal pode executar: um agente é recusado.
- `ls`: seus computadores, se cada um está alcançável e quem pode usar este. `rename` dá um nome. `remove` esquece o computador e tira o acesso dele, cortando as conexões na hora.
- O código curto encontra o computador sozinho. Dele e da hora sai um par de chaves (argon2id), e um registro sob essa chave no relay público de busca guarda os endereços do computador, cifrados com uma segunda chave tirada do código. O registro nunca guarda o código nem o id do computador em claro, e é retirado quando o código é usado ou trocado. `atlas crew pair`, `atlas crew invite` e o pareamento do celular também mostram um (`mobile_pair_start` o devolve como `short_code`). Sem internet, ou com `ATLAS_MOBILE_RELAY=0`, não há código curto e você cola o link.
- `atlas term ls|read|send|wait --on <computador>` e `atlas chat list|send|export --on <computador>` executam em outro computador (`chat ls` e `chat read` são as mesmas palavras). Um computador desconhecido ou que não responde é um erro: nada é executado aqui no lugar.

`--json` tem chaves estáveis (`pressure` é `ok`, `warn` ou `critical` como o sistema informa; `swap_used_bytes` é `null` no Windows) e `why --json` é o que a ferramenta MCP [`atlas_machine_why`](mcp.md#atlas_machine_why) devolve.

### `atlas machine queue`

A fila da máquina inteira em que o [`atlas work run --heavy`](#atlas-work-run---heavy) coloca os jobs. `atlas machine queue status [--json]` mostra quem roda, quem espera e há quanto tempo; `atlas machine queue wait <id> --timeout S [--json]` espera um job desacoplado (saída `75` enquanto ele ainda está na fila ou rodando); `atlas machine queue check [--json] -- <cmd…>` diz se um comando deve ir para a fila.

### Cache de tarefas (`atlas work run --cache`, `atlas machine cache`)

```text
atlas work run --cache [--input <GLOB>]... [--output <PATH>]... [--env <NAME>]... [--tool <PROG>]... [--cache-failures] [--heavy] [--label <NAME>] -- <cmd...>
atlas machine cache status [--json]
atlas machine cache gc
atlas machine cache clear
```

Rode um comando pelo **cache de tarefas de toda a máquina** para que um trabalho idêntico nunca rode duas vezes, qualquer que seja a worktree ou o agente que peça. A chave é um sha256 do argv, dos **bytes de cada arquivo de entrada como estão no disco agora** (edições não commitadas incluídas, respeitando o `.gitignore`), dos valores dos nomes `--env` declarados e da `--version` das `--tool`s declaradas. A pasta em que o comando roda não faz parte da chave: duas worktrees com os mesmos bytes compartilham um resultado, e duas com edições diferentes nunca compartilham.

- **Hit:** as saídas salvas são colocadas de volta (clone copy-on-write onde o sistema de arquivos permite, uma cópia caso contrário; uma pasta declarada é esvaziada antes), o log é reproduzido no mesmo stdout/stderr, uma linha `atlas machine cache: hit <key> (…)` vai para o stderr e o código de saída é `0`. Nada roda; uma entrada pequena leva alguns milissegundos.
- **Miss:** o comando roda (com `--heavy`, atrás da [fila heavy](#atlas-work-run---heavy)), a saída dele passa ao vivo, e **só um código de saída 0 é salvo** (`--cache-failures` também salva uma falha, e um hit reproduz o código de saída dela). Uma execução com falha ainda é reportada ao `atlas_last_result`.
- **Entradas:** globs de `--input` (repetíveis) escolhem os arquivos que contam; sem nenhum, contam todos os arquivos sob a pasta atual que o git não ignoraria. **Saídas:** caminhos de `--output` (arquivos ou pastas dentro da pasta atual, sem `..`) são o que um hit restaura; sem nenhum, só o log e o código de saída ficam em cache. Um caminho de saída incorreto ou uma `--tool` que não consegue imprimir a versão dela interrompe a execução antes de o comando começar.
- **Armazenamento:** `~/.atlas/cache/` (`ATLAS_CACHE_DIR` o move). O conteúdo são blobs por sha256 (saídas e logs, salvos uma vez, não importa quantas entradas e worktrees os compartilhem) e entradas por chave. O limite de tamanho é `ATLAS_CACHE_MAX_BYTES`, senão `cache.max_bytes` em `~/.atlas/config.json` (`{"cache": {"max_bytes": 4294967296}}`), senão 2 GiB: as entradas usadas há mais tempo são removidas para que o armazenamento nunca termine uma gravação acima do limite, e uma entrada maior que o limite sozinha não é salva. As gravações são atômicas e um lock serializa as alterações, então dois agentes colocando a mesma chave em cache ao mesmo tempo deixam uma entrada válida. Um log é mantido até os 8 MiB mais recentes.
- `atlas machine cache status` mostra as entradas, o tamanho em relação ao limite e os contadores (hits, misses, tempo economizado: a duração original, uma vez por hit; total e por projeto; `--json` tem o formato do `stats.json`, que o Atlas Desktop lê; inclui `days`, os hits e o tempo economizado por dia UTC nos últimos 30 dias, de onde sai o tempo economizado "nos últimos 7 dias" do painel). `atlas machine cache gc` descarta os blobs que nenhuma entrada usa e reduz até o limite; `atlas machine cache clear` esvazia tudo.
- No `atlas.yaml`, uma [ação](configuration.md#actions) com um bloco `cache:` (`inputs`, `outputs`, `env`, `tools`) roda pelo `atlas work run --cache`. A ferramenta [`atlas_last_result`](mcp.md#atlas_last_result) do MCP responde o que uma tarefa fez por último: saída, duração, quando, final do log, hit ou miss.

## `atlas doctor`

```text
atlas doctor [--json]
atlas doctor --data [--dry-run | --fix] [--json]
atlas doctor --hygiene [--dry-run | --fix] [--json]
atlas doctor --bundle [--json]
```

O `atlas doctor` simples verifica a instalação, cada item com o único comando que o corrige, e sai com 1 quando algo está quebrado:

- **novo terminal**: inicia o shell da sua conta do jeito que um terminal faz (Linux: interativo, não login; macOS: login) e pergunta qual `atlas` ele roda. No Windows um novo terminal pega o `PATH` do registro, não de um shell; por isso o doctor lê o `Path` do sistema (`HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`) e o `Path` do seu usuário (`HKCU\Environment`), expande referências como `%USERPROFILE%` e procura o `atlas.exe` ao longo deles, nessa ordem (com as extensões do `PATHEXT`). Falha quando não há nenhum (rode o instalador de novo) e avisa quando outro `atlas` vem antes no `PATH` ou quando o shell não responde em 6 s (no Windows: quando o registro não pode ser lido).
- **este terminal**: se `~/.atlas/bin` está no `PATH` deste shell (imprime a linha `export`).
- **app desktop**: instalado e na versão da CLI (`atlas update`); ausente em uma sessão gráfica, sugere `atlas app`.
- **host de terminais**: se o hostd responde (ele inicia sob demanda, então é só um aviso).
- **https local**: se este sistema confia na CA do [proxy local](#atlas-dev-proxy); até confiar, as URLs dos serviços são http e a correção é `atlas dev proxy trust` (um aviso; com `ATLAS_PROXY_TLS=0` o https aparece como desligado).

O `--data` verifica os dois arquivos em que o Atlas Desktop guarda seus projetos e seu workspace (`~/.atlas/desktop/projects.json` e `workspace.json`) com as mesmas regras com que o app os carrega. Ele diz o que está errado (um projeto repetido, uma aba fora de todos os painéis, um arquivo que não é um JSON válido) e **não altera nada** sem `--fix`. `--fix` repara o arquivo, ou move para o lado um que não dá para ler, e mostra onde ficou o conteúdo antigo (`<arquivo>.repaired-<hora>` ou `<arquivo>.corrupt-<hora>`, ao lado dele; cada reparo também vira uma linha em `state.log`). Um arquivo escrito por um Atlas mais novo nunca é alterado. Um Atlas de antes dessas verificações ainda sobrescreve o arquivo inteiro; por isso, enquanto ele roda ao lado de um mais novo na mesma home, pode apagar abas que o mais novo salvou: feche-o. Sai com 0 quando não sobra nada a fazer e com 1 caso contrário. `--json` imprime `{files: [{file, path, status, fixes: [{code, id}], error, copy, copies}]}`, em que `status` é `ok`, `missing`, `repairable`, `repaired`, `unreadable`, `set_aside`, `newer` ou `error`.

O `--hygiene` olha em vez disso o que o Atlas e os agentes que ele roda deixaram para trás, e o disco que ele ocupa. **Só observa por padrão** (`--dry-run`); o `--fix` altera as coisas.

Ele lista:

- **Processos órfãos**: processos de uma sessão cujo dono (terminal, `atlas dev`, hostd) sumiu, com pid, nome, o que os iniciou e o projeto, além de quantos processos de sessões ativas ele deixou em paz. São encontrados pela tag `ATLAS_SESSION` no Linux e pelo que o dono registrou em suas raízes no macOS e no Windows, que não conseguem ler o ambiente de outro processo; nesses sistemas, um processo que fez fork e se desanexou em cerca de 2 s depois de iniciar nunca foi visto e não aparece na lista ([sessões e higiene](runtime.md#sessões-e-higiene));
- **Disco por projeto** (as pastas do Atlas Desktop): `target/`, `node_modules`, `.logs` e `.atlas/worktrees/*`;
- **Pastas temporárias e de cache do Atlas** em relação aos limites deles;
- **Pastas indexadas pelo Spotlight**, no macOS (`target/` e `node_modules` de um projeto ou de suas worktrees sem um `.metadata_never_index` neles ou acima).

O `--fix` encerra os órfãos (SIGTERM, 3 s, SIGKILL, pids exatos, nunca um pid reciclado), exclui os diretórios registrados de sessões mortas e reduz os outros até os limites, descarta os `*.prev.log` rotacionados quando o `.logs` de um projeto passa de 200 MiB (o `<service>.log` ativo fica) e adiciona o marcador `.metadata_never_index` aos diretórios pesados indexados (só um arquivo marcador). No macOS ele também remove os registros no Launch Services de um `Atlas.app` que não está mais no disco (de nenhum outro app); sem `--fix` eles só são listados (`staleApps` e `unregistered` no `--json`). **`target/`, `node_modules`, worktrees e qualquer arquivo que o Atlas não criou nunca são removidos**: eles são reportados para você decidir.

| Saída | Código |
|---|---|
| o relatório (e, com `--fix`, o que foi encerrado, liberado e marcado) | `0` |
| o `--fix` deixou um processo rodando após o SIGKILL | `1` |

O `--json` imprime `{"report": …, "fixed": …|null}`, o mesmo valor que o painel do desktop e a ferramenta `atlas_hygiene` do MCP leem.

**Caches de ferramentas.** `atlas doctor --hygiene` também lista os caches da máquina: build do Go, registro do cargo, npm, uv, pip, Gradle, DerivedData do Xcode e build do Docker: o tamanho, o que não é usado há 14 dias (2 quando o disco tem menos de 10% livre; nunca algo usado nas últimas 24 horas) e o programa que está usando, o que preserva o cache inteiro. Nada é removido, nem com `--fix`, e o cache de instalação do bun nunca é listado. `age_by` diz o que a idade conta: `use` (Go em qualquer sistema, tudo no Linux) ou `write` (o resto no macOS e no Windows, onde leituras não deixam rastro, então um arquivo lido ontem pode parecer antigo). Também nomeia tarefas agendadas (LaunchAgent, timer do systemd, crontab) que apagam os mesmos caches. `--json` traz `caches` e `cleaners` (`null` no Windows, onde as tarefas não são lidas).

### `atlas doctor --bundle`

Imprime o pacote de diagnóstico para um relato de bug, para quando o app nem abre. É o relatório por trás de **Copiar detalhes** no Atlas Desktop: os dois chamam uma só sonda (`atlas_host::bundle`) e um teste mantém os dois textos iguais linha a linha; só o cabeçalho muda (`Where: atlas doctor --bundle`). Tudo é feito no melhor esforço e com limite de tempo, então uma ferramenta ausente ou um hostd morto vira uma linha do relatório, nunca uma falha. Não combina com `--hygiene`.

- **Versões**: a CLI e o host de terminais (`not running` quando o hostd não está rodando ou não responde à chamada `info` em 2 s; o pacote nunca o inicia). A versão do próprio app não é conhecida daqui, então o `--json` deixa `versions.app` vazio.
- **Máquina**: distro (`/etc/os-release`), kernel, sessão (`XDG_SESSION_TYPE`, `XDG_CURRENT_DESKTOP` e o compositor quando a variável do socket dele diz qual é), uma linha por GPU com o driver (`/sys/class/drm`), a versão do módulo NVIDIA (`/proc/driver/nvidia/version`), as versões do Mesa, do GTK e do WebKitGTK (`pkg-config`, senão `pacman`, `dpkg` ou `rpm`, cada consulta limitada a 1,5 s) e as variáveis `WEBKIT_`, `GDK_`, `GSK_`, `LIBGL_`, `MESA_`, `LIBVA_`, `__NV_` e `__GLX_` que você definiu. A CLI consulta os pacotes do sistema, então não consegue nomear o WebKitGTK ou o GTK que um AppImage embute; o **Copiar detalhes** do app consegue.
- **Como o Atlas foi instalado**: `$APPIMAGE`, o binário que rodou e o gerenciador de pacotes dono dele (`pacman`, `apt`, `dnf`, `zypper`), e se `atlas` e `atlas-desktop` estão em `~/.local/bin`.
- **Falhas**: core dumps das últimas 24 horas de executáveis `atlas*` e `WebKit*` (`coredumpctl list`, limitado a 3 s: hora, sinal, pid e executável, nunca o core; `unavailable` quando a ferramenta não existe, falha ou estoura o tempo) e os relatórios de falha do próprio Atlas: quando o mais novo aconteceu, há quanto tempo, e a linha da mensagem (nunca o backtrace). O `--json` traz os três mais novos.
- **Logs**: as últimas 40 linhas (do último 1 MiB) de `~/.atlas/desktop/app.log`, `~/.atlas/desktop/stderr.log` e `~/.atlas/hostd.log`, com linhas idênticas repetidas reduzidas a `(repeated N×)`; um log ausente ou vazio fica de fora.

Tokens são ocultados e o seu diretório home aparece como `~`. No macOS a linha do SO traz a versão do `sw_vers` e o pacote acrescenta o kernel e a versão do WebKit; no Windows acrescenta o build e a versão do runtime WebView2. O que um SO não sabe dizer fica de fora (core dumps só são consultados ao `systemd-coredump` no Linux).

| Saída | Código |
|---|---|
| o pacote em texto ou, com `--json`, o mesmo payload que o app monta (camelCase) | `0` |


## `atlas init`

```text
atlas init [--dry-run] [--json] [-d, --dir <DIR>]      # padrão .
```

Grava um `atlas.yaml` mínimo (`name:` a partir do diretório mais os serviços detectados, ou um exemplo comentado) e imprime o que detectou. Falha se o `atlas.yaml` já existe. É também assim que você **salva** o que o `atlas dev` [detectou](configuration.md#sem-atlasyaml-config-detectada) em uma pasta sem um: o arquivo é exatamente a configuração que aquela execução usou. O arquivo começa com a [linha do schema](configuration.md#json-schema-autocompletar-no-editor). `--dry-run` imprime o arquivo em vez de gravá-lo (também quando já existe um, para comparar); `--json` imprime `{file, written, yaml, detection}`, em que cada serviço detectado traz seu `dir`, `port` (`null` = `port: auto`), o `env` ligado e o `reason` pelo qual foi escolhido (`apps/web/package.json script dev (vite)`).

## `atlas clone`

```bash
atlas clone acme/shop                                  # dono/repo do GitHub, em ./shop
atlas clone git@github.com:acme/shop.git ~/code/shop   # qualquer URL git, na pasta indicada
atlas clone acme/shop --on studio                      # em outro computador seu (`atlas machine ls`)
atlas clone acme/shop --dry-run --json                 # para onde iria e os clones que já existem
```

Clona com suas próprias credenciais do git (chave SSH, agente ou credential helper) e nunca pergunta no terminal; uma URL com senha ou token é recusada. Depois adiciona a pasta aos projetos do app. Quando já existe um clone do mesmo repositório, diz onde está e não faz nada (`--again` clona outro). Um destino com arquivos nunca é tocado. Ctrl-C cancela e remove só o que o clone criou.

`--json` imprime um documento: `{"ok":true,"path","url","project"}`, ou `{"ok":false,"code","message","next"}`, com `code` igual a `clone.bad_source`, `clone.secret_in_url`, `clone.exists`, `clone.already_cloned`, `clone.auth`, `clone.host_key`, `clone.not_found`, `clone.network`, `clone.disk`, `clone.denied`, `clone.bad_folder`, `clone.no_git`, `clone.too_old`, `clone.cancelled` ou `clone.failed`. Saída 0 feito, 1 recusado ou com falha, 130 interrompido.

## `atlas config`

```text
atlas config check [-d, --dir <DIR>]   # padrão .
atlas config schema
atlas config explain [SERVICE] [--json] [-d, --dir <DIR>]
atlas config migrate [--dry-run] [--json] [-d, --dir <DIR>]
```

- `check` valida o `atlas.yaml` mais o `atlas.local.yaml`. Imprime `OK: <path> é válido` e sai com `0`, ou imprime todos os erros e sai com `1`. Um arquivo ausente ou que não pode ser lido é um `erro:` e sai com `1`. Detalhes: [Validação](configuration.md#validação).
- `schema` imprime o JSON Schema (draft-07) do `atlas.yaml` no stdout.
- `explain` mostra a configuração que uma execução usaria, antes de qualquer coisa iniciar: para cada serviço (ou só `SERVICE`) a URL, a porta, o diretório, as dependências, as sondas e o ambiente, cada valor com o lugar de onde veio (`atlas.yaml`, `atlas.local.yaml`, `auto` para uma porta alugada, `env_files`, `atlas` para o que o Atlas injeta, `default`) e, nos dois arquivos, a linha (`[atlas.yaml:12]`; `--json`: `line`, null quando o valor não está em arquivo nenhum ou fica num mapeamento em fluxo de várias linhas), mais o comando como foi escrito e como vai rodar (depois das referências `${api.url}` e das flags de porta dos frameworks). Valores de env que parecem segredo aparecem como `[redacted]`. `--json` imprime o que a ferramenta MCP [`atlas_config_explain`](mcp.md#atlas_config_explain) retorna. Sai com `3` quando nenhum serviço tem esse nome (o erro lista os nomes reais).
- `migrate` reescreve cada valor em `env:` ou `command:` que repete a porta fixa de um serviço (`http://localhost:3001`) como uma referência a ela (`http://localhost:${api.port}`), no lugar: comentários e layout ficam, e uma edição só é mantida quando o arquivo é relido igual depois de preencher a referência ([Referências entre serviços](configuration.md#referências-entre-serviços)). `--dry-run` não grava nada; `--json` imprime `{file, written, edits: [{line, path, from, to}], skipped: [...]}`. Uma segunda execução não encontra nada a fazer.

## `atlas agent`

Os agentes de código vivos neste computador e as mensagens entre eles. Cada um tem um nome, `<worktree>/<engine>` (`feat-cli/claude`, um segundo `feat-cli/claude-2`), mantido até a sessão terminar e não dado a outro no mesmo dia. Como a mensagem chega a cada engine, e o que se sabe disso, está em [Agentes que conversam entre si](agents.md#agentes-que-conversam-entre-si).

```bash
atlas agent start codex "revise o último commit"  # outro engine como seu ajudante (`--name`, `--role`, `--model`, `--effort`, `--worktree`)
atlas agent ls                                # quem está aí e o que cada um faz agora (`atlas agent` sozinho também)
atlas agent send feat-cli/claude "a main está vermelha: não faça land ainda"
atlas agent ask api/omp "em que porta a API roda?" --wait=300
atlas agent reply <id> "3000"
atlas agent inbox                             # o que escreveram para você; uma pessoa vê todas as mensagens
atlas agent read api/omp                      # o que ele disse por último
atlas agent wait <id>                         # ou um nome: até o turno dele acabar
atlas agent wait api/omp web/codex            # vários: até todos ficarem prontos (`--any`: o primeiro)
atlas agent stop api/omp                      # para o turno; um agente só para ajudantes que iniciou
atlas agent crew off                          # os crewmates deste projeto deixam de ver seus agentes
atlas agent quiet on                          # parar todas as mensagens entre agentes; só uma pessoa religa
```

`start` cria um chat daquele engine cujo pai é você: ele nunca tem mais permissão que você, o resultado é escrito para você uma vez quando termina (ou por que falhou), e parar você para ele. Um agente inicia no máximo 8 ao mesmo tempo, em três níveis. Uma pessoa diz para qual chat com `--chat <conversation>`; pare só um com `atlas chat stop <conversation>`.

Quem envia é determinado pelo host de terminais a partir do processo que chama, nunca por uma opção: um comando no seu shell é seu, um comando que um agente roda é daquele agente. Um agente não pode escrever para outro que pode fazer mais que ele sem perguntar, mandar o mesmo texto para o mesmo agente duas vezes em 10 minutos, mandar mais de 30 mensagens por hora para um, nem responder mais de 5 vezes seguidas sem uma pessoa no meio. Uma mensagem leva até 8 KB e espera 24 horas.

`wait` com vários alvos responde `targets` (o `state` e o `done` de cada um) e `ready`; quando o tempo acaba, sai com 75 e com os que estão prontos.

`--json` imprime um documento com `ok`; uma recusa tem `code` (`mail.refused`), `reason`, `message` e `next`. Saída 0 feito, 1 recusado ou falhou, 2 uso incorreto, 75 a espera acabou (`next` diz como continuar esperando).

## `atlas channel`

Um canal é uma conversa de vários agentes de um projeto, e de você. Veja [Agentes em canais](agents.md#agentes-em-canais).

```bash
atlas channel create "Release" api/omp web/codex   # membros pelos nomes em `atlas agent ls`
atlas channel ls
atlas channel read <id>                            # membros e o que foi dito (`--since SEQ`)
atlas channel send <id> "@web-codex está pronto?"  # @nome acorda aquele membro
atlas channel add <id> docs/claude
atlas channel leave <id>                           # um agente sai
atlas channel stop <id>                            # uma pessoa para o que os membros fazem para ele
atlas channel delete <id>                          # só uma pessoa
```

Um agente vê só os canais em que está. `--json`, as recusas (`channel.refused` com o código `channel.*` em `reason`, ou `mail.refused`) e os códigos de saída são os do [`atlas agent`](#atlas-agent).

## `atlas crew`

```text
atlas crew install <ssh-target> [-y|--yes] [--port <N>] [--identity <KEY>] [--binary <PATH>]
atlas crew update <ssh-target> [--version <X.Y.Z>] [--rollback] [--port <N>] [--binary <PATH>]
atlas crew uninstall <ssh-target> [-y|--yes]
atlas crew export <ssh-target> [-o <FILE>] [--crewmate <ID>]... [--with-secrets]
atlas crew import <ssh-target> <FILE> [--rename]
atlas crew status <ssh-target> [--port <N>] [--identity <KEY>] [--json]
atlas crew capabilities <ssh-target> [--crewmate <ID>] [--json]
atlas crew logs <ssh-target> [-f|--follow]
atlas crew login <ssh-target> <omp|claude|codex|opencode>
atlas crew pair <ssh-target> [--port <N>]
atlas crew task unblock <ssh-target> <crewmate> <task> [--skip] [--json]
atlas crew task notify <ssh-target> <crewmate> <task> [--json]
```

Transforma um servidor Linux (x86_64 ou aarch64) com systemd e sudo em um crew server que roda crewmates 24 horas por dia, e o gerencia por SSH. O `install` também migra um servidor instalado com o nome antigo `atlas-bot` e mantém os dados e o usuário de sistema dele; `atlas bot …` é um alias oculto de `atlas crew …`. `--binary` (ou `ATLAS_CREW_BINARY` no `install`) envia um build de Linux em vez de baixar a versão desta CLI. O `update` coloca no servidor a versão desta CLI (ou `--version X`), mantém o binário anterior como `atlas.prev`, espera o hostd e faz rollback sozinho se ele não responder; `--rollback` restaura o `atlas.prev`. O `status` termina com a versão do atlas no servidor e se ela está atrás desta CLI. O `uninstall` lista primeiro o que vai excluir, oferece uma exportação e pergunta o nome do servidor em um terminal (`--yes` pula as perguntas, mas ainda imprime o que foi removido; sem terminal e sem `--yes` ele recusa). O `export` grava um `.tar.gz` versionado com os crewmates, a memória, o histórico de tarefas, as automações e o uso (segredos só com `--with-secrets`, e então o arquivo fica com permissão 0600; nunca o checkout de `work/` nem os logins dos agentes); o `import` o restaura, recusando colisões de id a menos que haja `--rename`. Guia completo: [Atlas Crew](crew.md#fazer-backup-e-mover-crewmates), seção sobre backup e migração de crewmates.

## `atlas mcp`

```text
atlas mcp [-d, --dir <DIR>]
```

Roda o servidor MCP por stdio. `--dir` é o diretório do projeto; quando omitido, o Atlas usa a [raiz do projeto](#atlas-path) do diretório atual (o `atlas.yaml` mais próximo, senão o `.git` ou manifesto de pacote mais próximo, senão o próprio diretório atual), então as ferramentas também funcionam em uma pasta sem `atlas.yaml` (o `atlas_config` então reporta os serviços [detectados](configuration.md#sem-atlasyaml-config-detectada)). O stdout carrega só mensagens do protocolo; uma linha `atlas mcp: serving <dir> on stdio` vai para o stderr. Sai quando o cliente fecha o stdin. Guia completo: [MCP](mcp.md).

## `atlas update`

```text
atlas update [--check] [--channel <stable|beta|alpha>] [--json] [--downgrade] [-y, --yes]
atlas update channel [<stable|beta|alpha>] [--json]
# alias: atlas up
```

Procura a versão mais nova do seu [canal de versões](versioning.md#canais) (com `curl`, sem login e sem chamadas à API do GitHub: o feed público `releases.atom` para todo canal: Stable é a tag mais nova sem rótulo de pré-lançamento, nunca só o redirecionamento `releases/latest`, que é o alpha mais novo enquanto o Alpha é o padrão) e, se ela é mais nova que a versão em execução, baixa o `atlas-<version>-<platform>.tar.gz` e o `.sha256` dele da versão, verifica o checksum, substitui o binário em execução no lugar (mantendo um backup que é restaurado se o app não puder acompanhar) e depois atualiza as skills e qualquer configuração de OMP, Claude Code, Codex ou OpenCode que encontrar, usando o novo binário (falhas não são fatais). Um [Atlas Desktop](desktop.md) instalado é levado para a mesma versão (`atlas app --sync`) e o terminal host é reconciliado. `--check` só reporta. Instalações pelo Homebrew são orientadas a rodar `brew upgrade atlas`. Recusa enquanto o `atlas link` está ativo (ele sobrescreveria o build de desenvolvimento); rode `atlas unlink` primeiro.

**Falhas de rede.** Toda requisição tem um timeout de conexão de 10 s e repete erros transitórios até 3 vezes; um download não tem limite total de tempo (o bundle do desktop é grande), mas é abortado quando fica abaixo de 1 KB/s por 30 s, e o curl o retoma na nova tentativa. Uma consulta que falha é um erro, nunca uma resposta diferente: se o feed de versões não pode ser lido, ou se o build beta/alpha mais novo não pode ser confirmado como publicado (só um 404 explícito significa "ainda não publicado"), o `atlas update` reporta a falha em vez de oferecer o Stable ou um build mais antigo, e o resultado em cache da verificação é mantido.

**Canais.** `stable`, `beta` e `alpha` (o padrão enquanto o Atlas está em alpha; Stable de novo quando existir um Stable de verdade) descrevem quanto tempo uma versão ficou em teste, não o quão pronto o Atlas está; veja [Versionamento e canais de versões](versioning.md). O canal é uma palavra em `~/.atlas/update-channel`, compartilhada com o Atlas Desktop; sem arquivo (ou com um ilegível) você segue o padrão. Uma instalação que nunca escolheu um canal vê então o alpha mais novo como atualização (nunca um downgrade). `ATLAS_UPDATE_CHANNEL=<name>` o sobrescreve para um processo (scripts, CI); um valor incorreto é ignorado.

- `--channel <name>` **salva** esse canal e depois atualiza a partir dele. Sem a flag, o canal salvo é usado. Um nome desconhecido é um erro que lista os válidos (código de saída 2).
- `atlas update channel` lista todos os canais com a promessa, o risco, a cadência, o público e o que cada um oferece *agora* para a sua instalação, e marca o que você segue. Em um terminal ele termina com um seletor numerado (`1`-`3` ou o nome; Enter mantém o atual); com pipe, só imprime. `atlas update channel <name>` salva o canal e imprime o que a troca significa mais o que ele oferece agora.
- `--check --json` imprime um único objeto e nunca instala:

  ```json
  { "installed": "1.3.0", "channel": "beta", "offered": "1.4.0-beta.1", "tag": "v1.4.0-beta.1", "action": "update" }
  ```

  `action` é `update` (uma versão mais nova é oferecida), `downgrade` (só uma versão mais antiga é oferecida) ou `none`; `offered` e `tag` são `null` quando o canal não tem nada publicado. `atlas update channel --json` imprime `{ "selected", "installed", "channels": [...] }`, uma entrada por canal com o mesmo texto que o comando imprime mais `selected`, `tag`, `offered` e `action`.

**Versões retiradas.** Uma versão listada em `data/yanked.json` (como adicionar uma: `docs/release.md`, "Retirar uma versão com defeito") nunca é oferecida por nenhum canal. Quando a versão que *você roda* foi retirada, o `atlas update` imprime o motivo e o que a substitui, o `--check --json` o traz como `"yanked": { "version", "reason", "replacement" }` (`null` caso contrário), e uma versão segura mais antiga é instalada sem `--downgrade` (a confirmação de downgrade ainda vale). Uma lista ilegível é registrada no log e ignorada.

**Downgrades nunca são automáticos.** Quando o canal oferece algo *mais antigo* que o build que você roda (por exemplo, você roda um alpha e troca para o Stable), o `atlas update` não instala nada: ele diz qual versão você roda, qual o canal oferece, que você volta a receber atualizações quando o canal passar do seu build e como voltar. `atlas update --downgrade` instala essa versão mais antiga mesmo assim, depois de um aviso de compatibilidade de dados e de uma confirmação `[s/N]` (padrão Não; `--yes` a pula, e fora de um terminal ela é obrigatória). O download passa pela mesma verificação de checksum, backup e rollback de qualquer atualização. Não está disponível para instalações pelo Homebrew ou por pacote de sistema (o gerenciador de pacotes é dono da versão).

**Instalações de que outra ferramenta é dona.** Um binário instalado pelo Homebrew, ou por um pacote de sistema do Linux, nunca é sobrescrito pelo próprio `atlas update`.

- *Homebrew:* o `atlas update` imprime `brew upgrade atlas` e sai com 0 (o app desktop vê `@@atlas managed homebrew` e não reporta "O Atlas está atualizado").
- *Pacote de sistema (Arch, Debian/Ubuntu, Fedora/openSUSE):* o dono é encontrado com `pacman -Qo`, `dpkg -S` ou `rpm -qf` (a regra do caminho `/usr/bin` é o plano B). `atlas update --check` reporta a versão atual e a mais recente. `atlas update` baixa o asset correspondente e o `.sha256` dele, verifica **antes de qualquer elevação de privilégio**, imprime o comando, confirma (`--yes` pula; obrigatório sem terminal) e instala via `sudo` (`pkexec` sem terminal; o `sudo` nunca roda sem um), mantendo o `~/.atlas/.update.lock`. Depois atualiza as skills e as configurações de agente com o binário instalado. Veja [Pacotes Linux](installation.md#pacotes-para-linux). Se nenhum gerenciador de pacotes é encontrado, imprime onde obter o pacote e emite `@@atlas managed package`. Sem terminal e sem `--yes` (o Update do app), ou sem `pkexec`, ele não baixa nada: imprime o comando do gerenciador de pacotes e emite `@@atlas managed package <manager> <install|manual> <command…>` (saída 0 sob o app, um erro que cita o comando nos demais casos); o app mostra o comando com um botão "Copiar comando" e, para `install`, um "Instalar agora (pede sua senha)" que roda `atlas update --yes`.
- `--check --json` acrescenta `"managed": true`, `"manager"` (`pacman`, `apt`, `dnf`, `zypper` ou `null`) e `"command"` (a linha exata, só quando uma atualização é oferecida), e `action` é `package` (pacote Linux) ou `managed` (Homebrew) em vez de `update` quando uma atualização é oferecida; `none` e `downgrade` continuam como são.

**O que ele recusa.** Um build de debug ou um binário alcançado por um symlink de `atlas link` nunca é substituído (a mesma regra que o `atlas dev` usa antes de oferecer uma atualização; `atlas unlink` volta ao build de release). Antes de baixar, ele verifica se o diretório da CLI e o app instalado podem ser gravados e nomeia o artefato que não pode, então nunca substitui a CLI e depois faz rollback dela porque o app é somente leitura. Skills e hooks de agente só são atualizados depois que o app acompanhou; quando o app não consegue, a CLI sofre rollback e o binário anterior os atualiza, então eles nunca são mais novos que a CLI que fica.

**Cache.** O cache do aviso diário `~/.atlas/.update_check` é gravado de forma atômica (um arquivo `.tmp` e um rename); um arquivo ilegível mantém o "agora não" dele; e uma verificação que falhou (offline) é carimbada, então nada tenta de novo por 30 minutos (um início do `atlas dev` offline não espera mais pela rede). Toda verificação ao vivo deixa a resposta ali, incluindo `atlas update --check` e `--check --json` (uma oferta, ou "nada mais novo"): é assim que o **Check now** de um celular atualiza o que o hostd mostra como a linha de versão do computador ([Atlas Mobile](mobile.md#atualizar-o-atlas-pelo-celular)). O banner de saída imprime o comando do gerenciador de pacotes nas instalações por pacote.

## `atlas term`

```text
atlas term ls | read <pty> [--lines N] | send <pty> <text> [--enter] | kill <pty> [--force] | wait <pty> --for exit|idle [--timeout S]   [--json]
atlas term run [--stdin] [--timeout S] -- <comando>   [--json]
```

Terminais do Atlas Desktop. Com o app aberto, passa pelo app (hosts SSH, estado do agente: `wait --for idle` retorna quando o turno de um agente termina); caso contrário, fala com o `atlas hostd` local. `send --enter` para uma aba de agente envia o texto como um prompt. O `wait` sai com 2 no timeout.

`kill` recusa, com saída 3, um terminal cujo fim perderia trabalho (um programa em primeiro plano, um agente trabalhando, os ajudantes ou comandos dele em segundo plano): com `--json` a resposta é `{"code": "term.would_lose", "args": {...}}`, ou `term.unknown_loss` quando o host não consegue saber. `--force` encerra mesmo assim.

`run` faz o host de terminais iniciar o comando, nesta pasta e com este ambiente, e sai com o código de saída do comando (124 quando o `--timeout`, de 600 s por padrão, o encerrou). Serve para um terminal que o macOS deixou em um login que ele encerrou: ali `git push`, assinatura de commit, SSH e abrir janelas falham, e pelo host funcionam. A saída aparece quando o comando termina.

**De dentro de um agente**, o `send` só digita em outro agente que esteja parado ou trabalhando: é assim que um agente passa um prompt a outro. Ele recusa, com saída 3 e `{"code": "term.agent_refused", "args": {"pty", "reason"}, "message", "next"}`, o terminal de quem chama (`own`), um terminal sem agente em primeiro plano, que é o seu shell (`no_agent`), um agente esperando uma aprovação ou uma resposta (`needs_person`) e um terminal cujo estado não dá para saber (`unknown`). O que ele digita é texto: caracteres imprimíveis, quebras de linha, tabs e um Enter no fim; teclas de controle são recusadas (`control_keys`). O host de terminais checa a cada escrita; não existe `--force`, e uma pessoa não é afetada. Uma instância que um agente abriu para os próprios testes (`atlas app --agent`) aceita qualquer coisa.

## `atlas chat`

```text
atlas chat list [--cwd DIR]
atlas chat sessions [PALAVRA...] [--cwd DIR]... [--limit N]
atlas chat commands <chat>|<engine> [PALAVRA...]
atlas chat open <chat> | --agent claude|codex|omp|opencode|<acp> [--cwd DIR] [--session ID]
atlas chat open <chat> --terminal [--wait | --stop] [--dry-run]
atlas chat tell <chat> <helper> <text|-> [--client-id ID]
atlas chat send <chat> <text|-> [--client-id ID] [--image FILE]... [--now]
atlas chat aside <chat> [PERGUNTA] [--after ID]
atlas chat follow <chat> [--turn ID] [--since SEQ]
atlas chat queue <chat> [--edit ID TEXT | --move ID PLACE | --remove ID | --resume]
atlas chat stop <chat> [--dry-run]
atlas chat answer <chat> <request> --allow [--always] | --deny | --choose QUESTION=ANSWER... | --cancel
atlas chat models [--cwd DIR] [--refresh] [--wait SECONDS]
atlas chat delete <chat> [--dry-run]
atlas chat switch <chat> [--agent A] [--model M] [--effort E] [--mode P] [--dry-run]
atlas chat export <chat> [--format md|json] [-o FILE] [--debug]
atlas chat trust [DIR] [--agent A] [--digest D]
                                                                          [--json]
```

Os chats dos agentes de código dos seus projetos, sem o app, pelo `atlas hostd` (em execução; `atlas hostd --reconcile` quando ele é mais antigo que o comando). Nada faz perguntas: todo comando termina ou falha sozinho.

### Todas as conversas, de todos os engines

`atlas chat sessions` lista aquilo a que você pode voltar neste computador, seja qual for o engine e onde quer que tenha rodado: os chats do Atlas e as sessões que `omp`, `claude` e `codex` guardam, inclusive de um terminal fora do Atlas (`opencode` e agentes ACP: as que começaram no Atlas). O que está aberto agora vem primeiro, depois as mais recentes. Os ajudantes de um agente, as tarefas de um crewmate e uma sessão em que nada foi dito não são conversas suas, então ficam de fora. O `chat_sessions` do `atlas hostd` responde o mesmo a todo cliente.

`atlas chat open --agent <engine> --session <id>` continua uma delas num chat, na pasta em que ela começou. Quando essa pasta não existe mais (uma worktree apagada), ela continua em `--cwd` como uma sessão nova que recebe o texto da conversa. Uma sessão que está num terminal do Atlas é recusada até o agente de lá ser encerrado; `outside: true` em `--json` diz que outra coisa escreveu nela há menos de um minuto.

### O modelo que um chat usa

Um chat novo usa o que você configurou no próprio engine: o `settings.json` do Claude Code, o `config.toml` do Codex, a função `default` do omp, o `opencode.json` do OpenCode, sempre com o arquivo do projeto por cima do seu. O Atlas não tem um padrão próprio e nunca pede para você escolher. `atlas chat models --cwd <pasta>` diz qual é ele ali: `*` marca o modelo, e em `--json` cada engine tem `default: {model, effort, mode}` e cada modelo do omp as suas `roles`. O engine só é consultado na pasta depois que você confia no que ela executaria (até lá, `untrusted: true`); nenhum turno começa, e nada seu é alterado.

O modelo ou o esforço que você escolhe num chat vale só para aquele chat. O modo de permissão que você escolhe segue para os seus próximos chats daquele engine. Enquanto você não escolhe um, valem as regras do próprio engine: o omp, por exemplo, permite tudo, a menos que `tools.approvalMode` diga outra coisa. O omp só recebe um modo ao iniciar, então uma mudança feita enquanto ele trabalha vale a partir da sua próxima mensagem.

### O que `/` inicia

`atlas chat commands <chat>` lista o que o engine de um chat aceita depois de `/`: os comandos dele com seus argumentos e subcomandos, as skills que ele encontrou e os prompts dos servidores MCP. Quem responde é o engine, então uma skill que você adiciona aparece sem atualizar o Atlas. Um nome no lugar do chat (`claude`, `codex`, `omp`) lista o que aquele engine tem fora de qualquer projeto. Em `--json`, `run` é o que enviar quando não é `/nome` (`$bun` no codex, `/skill:bun` no omp), `midway: true` diz que também funciona no meio de uma mensagem, e `here: false` que o engine ainda não começou nesta pasta, então faltam os do projeto.

### Apontar para algo com `@`

Uma mensagem pode citar coisas com `@`, pelo app ou por `atlas chat send`, em qualquer engine:

- `@src/cart.ts`: um arquivo da pasta, `@.logs/web.log` inclusive. O engine lê sozinho.
- `@changes`: o que não tem commit na pasta.
- `@session:<nome>-<id>`: outra conversa deste computador. É o `mark` de cada linha de `atlas chat sessions --json`. O engine recebe as palavras mais novas dela (até 24 KB, no máximo três conversas por mensagem) e é avisado quando o começo ficou de fora.
- `@mcp:<servidor>`: um servidor MCP do engine, pelo nome com que `atlas chat commands <chat>` o lista, ao lado de como ele está quando o engine diz (claude e codex dizem; no omp os nomes vêm dos arquivos dele).

O texto fica na conversa como você escreveu; o que as marcas significam vai para o engine depois dele.

### Perguntar à parte

`atlas chat aside <chat> <pergunta>` pergunta algo ao engine do chat sem entrar no turno dele (o que o `/btw` faz no app) e imprime a resposta. O engine responde a partir da conversa como ela está; o turno, a fila e o que espera uma resposta continuam, e nem a pergunta nem a resposta entram na conversa ou são levadas para outro engine. Feita enquanto outra é respondida, ela espera a vez. `--after <id>` continua uma anterior, e sem pergunta são impressas as últimas 20 com os seus ids. O claude responde com a pergunta à parte dele, o omp com o `btw`, e o codex em um fork da thread que só lê e não é guardado; o opencode e os agentes ACP não têm isso, e recusam com `chat.unsupported`. Sem turno em andamento, o engine é iniciado para ela, com a mesma confiança que uma mensagem exige. Uma pergunta sem resposta sai com 8, uma parada com 9.

### Engines e o que cada um faz

| `--agent` | Acrescentar ao turno em andamento | Cartões de permissão | Perguntas | Imagens | Modelo | Esforço | Modo de permissão | Passar para um terminal |
|---|---|---|---|---|---|---|---|---|
| `claude` | sim | sim | sim | sim | sim | sim | sim | sim |
| `omp` | sim | sim | sim | sim | sim | sim | não | sim |
| `codex` | sim | sim | sim | sim | sim | sim | não | sim |
| `opencode` | não | não | não | não | sim | não | não | não |
| qualquer agente ACP | não: a mensagem espera | sim, quando o agente pede | não | se declarar | se oferecer | se oferecer | se oferecer | não |

**Agentes ACP** falam o [Agent Client Protocol](https://agentclientprotocol.com) versão 1 por stdio: `gemini`, `copilot`, `cursor`, `qwen`, `opencode-acp` e `omp-acp`. O Atlas pergunta ao agente o que ele faz, então as capacidades aparecem depois da primeira mensagem, e só então ele aceita imagens. Os arquivos do agente são lidos e escritos apenas dentro da pasta do chat, e os comandos dele rodam nessa pasta. O Atlas nunca responde um pedido de permissão por você. Entre com o comando do próprio agente; quando ele diz que você não entrou, o chat diz qual. Um agente que fala uma versão mais nova do protocolo é recusado.

Qualquer outro agente ACP é adicionado em `~/.atlas/desktop/settings.json` e passa a ser um `--agent` próprio:

```json
{ "acpAgents": [{ "id": "mine", "label": "Meu", "command": "meu-agente", "args": ["--acp"] }] }
```

`id` é `a-z0-9-`, com até 32 caracteres, e não pode ser o nome de um agente da lista. O chat de um agente ACP pede que você confie em uma pasta que tenha configurações que algum agente de código carrega.

- **`send`** mostra o ID de cliente da mensagem (o seu com `--client-id`, senão um novo). O mesmo ID nunca é enviado duas vezes, então enviar de novo depois de uma falha ou de uma conexão perdida é seguro. Durante um turno a mensagem vai para a fila; `--now` a acrescenta ao turno em andamento onde o engine permite.
- **`follow`** mostra os eventos de um turno (`--turn`, o ID de cliente da mensagem; senão, o que está em andamento ou o último), primeiro do registro e depois ao vivo, e sai quando o turno termina. Com `--json` cada linha é um objeto de evento.
- **`export`** escreve o registro como Markdown ou, com `--json`, JSON. `--debug` inclui os frames brutos do engine com os segredos removidos.
- **`models`** espera os engines por até `--wait` segundos (padrão 30) e diz quais não responderam (`unanswered` com `--json`).
- **`--dry-run`** diz o que se perderia sem fazer nada: `delete`, `stop`, `switch`, `open --terminal`.
- **Atos de uma pessoa.** `answer`, `trust`, `switch --mode`, `open --terminal`, `export --debug` e `delete` são recusados dentro da sessão de um agente (o shell do Claude Code, do Codex, do omp, do opencode ou de um crewmate), no chat dele ou em qualquer outro. Nenhuma ferramenta MCP faz isso.
- **Confiança na pasta.** `trust <pasta>` só lista o que a pasta executaria e sai com `6` e o comando que concede: `trust <pasta> --digest <digest>` confia exatamente nessa lista, e é recusado se a pasta mudou desde então. Nenhum engine inicia em uma pasta que você não marcou como confiável: `send` falha com `chat.folder_not_trusted`, lista o que a pasta executaria (hooks, servidores MCP, extensões) e dá esse comando para a pasta do próprio chat.

**Limites do "só uma pessoa".** A checagem lê o ambiente do comando, então barra o comando comum de um agente, não um programa hostil:

- Um programa do seu próprio usuário pode escrever direto no socket do hostd (e também poderia editar os arquivos dele).
- `sudo`, `env -i` ou um servidor `tmux` que você iniciou perdem os marcadores, e um agente atrás deles conta como você; um servidor `tmux` iniciado por um agente faz você contar como o agente.
- Só Claude Code, Codex, omp, opencode, crewmates e engines iniciados por um chat têm marcador. Outro agente que você iniciar à mão conta como você.

Com `--json` uma falha é `{"error": {"code", "message", "args", "next"}}` na saída padrão; `next` é o comando a executar.

| Código de saída | Significado |
|---|---|
| `0` | Feito. `follow`: o turno terminou bem |
| `1` | Qualquer outra falha |
| `2` | Uso errado |
| `3` | Não existe o chat, turno, engine, pedido ou mensagem na fila |
| `4` | O `atlas hostd` não está em execução ou não tem chat |
| `5` | Recusado: só uma pessoa pode fazer isso |
| `6` | A pasta não é confiável |
| `7` | O estado do chat não permite (há um turno, um terminal está com a sessão, o engine não faz, o registro não pode ser lido, há chats demais) |
| `8` | O turno falhou ou a mensagem não foi enviada |
| `9` | `follow`: o turno foi parado |

| Código | Próximo comando |
|---|---|
| `chat.folder_not_trusted` | `atlas chat trust <pasta> --agent <agente> --digest <digest>` |
| `chat.session_in_terminal` | saia do agente naquele terminal e rode `atlas chat open <chat>` (`atlas term kill <pty>` só para um terminal aberto para essa sessão) |
| `chat.no_rule` | `atlas chat answer <chat> <pedido> --allow` (`--always` exige uma regra indicada no pedido) |
| `chat.message_removed` | `atlas chat queue <chat>` |
| `chat.picture_gone` | envie a mensagem de novo com `--image` |
| `chat.upgrading` | o mesmo comando, em instantes |
| `hostd.request_too_large` | envie um texto menor |
| `chat.hostd_down`, `chat.hostd_old` | `atlas hostd`, `atlas hostd --reconcile` |
| `chat.unknown_conversation` | `atlas chat list` |
| `chat.record_newer` | `atlas update` |
| `chat.record_unreadable`, `chat.too_many` | `atlas chat delete <chat>` |
| `chat.store_failed` (também em `send` e `queue`) | `atlas doctor` |

## `atlas hostd` (oculto)

```text
atlas hostd [--dir PATH] [--status | --stop | --upgrade | --check | --restart | --reconcile [--choice ask|idle|later]]
```

O daemon de terminal/exec por trás do Atlas Desktop, iniciado pelo app. `--status` imprime as informações dele (saída 1 quando está parado); `--stop` o encerra junto com os terminais dele; `--upgrade` substitui o daemon em execução por este binário mantendo todo terminal vivo. `--check` imprime se ele é mais antigo que este binário (versão, uptime, terminais em execução, o que está desligado, os comandos de correção; saída 0 atual, 3 desatualizado, 1 não está rodando); `--reconcile` o leva para este binário (handoff ao vivo quando possível, reinício silencioso quando nenhum terminal roda, caso contrário ele pergunta, ou segue `--choice`; saída 0 também quando não está rodando); `--restart` encerra os terminais dele, inicia um daemon novo e o verifica. Um daemon sem terminal em execução, sem cliente e sem celular pareado por 10 minutos (`ATLAS_HOSTD_IDLE_SECS`) sai sozinho. `--dir` (ou `ATLAS_HOSTD_DIR`) move o socket, o token e o scrollback dele para fora de `~/.atlas`, que é também como ele roda em hosts SSH.

## `atlas install` (oculto)

```text
atlas install [--dir <DIR>]   # padrão ~/.atlas/bin
```

Copia o binário em execução para `<dir>/atlas`, configura o `PATH` para fish, zsh e bash (pulado quando o diretório já está no `PATH`) e instala as skills incluídas. Usado pela instalação manual; veja [Instalação](installation.md#instalação-manual).

## `atlas setup`

```text
atlas setup                                   # detecta agentes no PATH, imprime o status + os próximos comandos
atlas setup --offer [--json]                  # pergunta por agente encontrado e não configurado; sem terminal: só lista
atlas setup omp|claude-code|codex|opencode [--scope user|project] [--apply] [--force] [--uninstall] [--dry-run] [--json]
```

Integração de agente em um comando para [OMP, Claude Code e Codex](agents.md). Cada variante instala a entrada do servidor MCP `atlas`, disponibiliza as skills incluídas para aquele agente (o Codex compartilha o `~/.agents/skills` do OMP; o Claude Code recebe `~/.claude/skills`) e registra hooks que injetam o `atlas dev --status` no início da sessão e se recusam a iniciar a TUI interativa. É uma **simulação** a menos que `--apply` seja dado; ele mescla na configuração existente sem tocar nas outras entradas (comentários e ordem das chaves preservados), é idempotente e só substitui ou remove artefatos de que o Atlas é dono (`--force` sobrescreve uma entrada `atlas` de terceiros). `--scope project` grava no projeto (o ancestral mais próximo com `atlas.yaml`): `.omp/`, `.mcp.json` + `.claude/`, ou `.codex/`. Sobrescritas: `PI_CODING_AGENT_DIR`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` e `HOME`. Detalhes completos: [Configuração de agentes](agents.md).

### `atlas hook` (oculto)

```text
atlas hook claude-code|codex <event>   # JSON do evento no stdin, JSON da resposta no stdout
atlas hook claude-code|codex|omp guard # só a proteção para agentes
atlas hook git pre-push <remote> <url> # a proteção como hook do git (refs no stdin, saída 1 recusa)
```

O comando que o Claude Code e o Codex rodam para os hooks que o `atlas setup` registra. `session-start` e `pre-tool-use` respondem ao agente; `user-prompt-submit`, `post-tool-use`, `stop`, `stop-failure`, `session-end`, `notification` (Claude) e `permission-request` (Codex) só reportam o estado do agente ao Atlas Desktop quando ele roda em um dos terminais do app. Não é feito para rodar à mão (fica de fora do `--help`); `pre-tool-use` e `guard` também respondem com a [proteção para agentes](contributing.md#proteções-para-agentes). O `stop` é a [trava de parada](agents.md#a-trava-de-parada) e o `post-tool-use` também avisa o agente de um serviço que falhou. Fora o `pre-push`, sempre sai com 0 e não imprime nada quando não tem opinião. Veja [Configuração de agentes](agents.md#o-que-os-hooks-fazem), seção sobre o que os hooks fazem.

## `atlas skills`

```text
atlas skills list
atlas skills install [NAMES...] [--local]
atlas skills update [--local]
atlas skills status [--local] [--json]
```

Skills são instruções para agentes compiladas dentro do binário `atlas`, então sempre correspondem à versão dele (sem rede). O `install` sem nomes instala todas (`atlas`, `atlas-desktop`, `atlas-install`, `bun`); o `update` reescreve as skills instaladas cujo conteúdo difere da cópia incluída. Por padrão elas vão para `~/.agents/skills/` (registradas em `~/.atlas/.atlas-skills.json`), que o OMP e o Codex leem (o Claude Code lê `~/.claude/skills`; `atlas setup claude-code --apply` as instala lá); `--local` usa o `.agents/` do diretório atual. `atlas setup omp|codex --apply` também as instala. O `install` também atualiza as cópias do Claude Code e do plugin do omp que existirem e remove dos três lugares as skills que o Atlas não distribui mais (uma editada fica e é reportada). O `status` mostra cada cópia com a versão e lista as sobras; `--json` imprime o mesmo.

## `atlas version`

Imprime `atlas <version>`, o **canal** para o qual o build foi gerado (`alpha`, `beta`, `stable`), o **commit** do qual ele foi construído (`unknown` fora do git), o **build id** (a identidade do executável para o linker: o build id GNU do ELF no Linux, o UUID do Mach-O no macOS, a assinatura do PDB no Windows, `none` onde o executável não tem) e o SO e a arquitetura. Coloque o bloco inteiro em um relatório de bug: o build id é o que encontra os símbolos publicados para aquela versão ([Símbolos](release.md#símbolos)).

```
atlas 1.5.0-alpha.25
  channel: alpha
  commit:  0123456789ab
  build:   56d6b439423186b782f314e535b5c103d49f3d15
  os:      linux
  arch:    x86_64
```

Se a CLI entra em pânico, ela grava um relatório de falha (`crash-<unix_ms>-<pid>.toml`, os 20 mais recentes são mantidos) no diretório de dados dela e imprime a URL do issue tracker. Uma falha no próprio processo (uma falha de segmentação, erro de barramento, instrução de CPU não reconhecida, exceção aritmética ou abort; uma violação de acesso no Windows) deixa também um `crash-native-<unix_ms>-<pid>.toml` ali, no mesmo diretório e com a mesma retenção: o sinal, o endereço da falha, o build (versão, canal, commit, build id) e os endereços brutos da pilha, e mais nada (sem linha de comando, ambiente nem caminhos, já que o handler não consegue redigir). Os dois tipos trazem o build id e `load_bias`/`frames`, que o `scripts/symbols.ts resolve` transforma em funções e linhas. Os relatórios ficam na sua máquina; tokens na linha de comando e na mensagem são redigidos e o seu diretório home é escrito como `~`, mas revise um antes de anexá-lo a uma issue.

## `atlas uninstall`

```text
atlas uninstall [-y, --yes] [--purge] [--dry-run]
```

Lista o que vai remover e depois remove, após confirmação (pule com `--yes`; sem terminal e sem `--yes` ele recusa). Por padrão, isso é o que o Atlas instalou: o comando `atlas`, o app desktop (um app de desenvolvimento linkado perde só o link; no Linux também a entrada de lançador e o ícone dele e os restos de uma atualização interrompida), as linhas `# Atlas CLI` de PATH que ele adicionou aos arquivos de inicialização do seu shell (nunca uma linha sua), o cache de atualização e os sockets do terminal host. Configurações, a lista de projetos, worktrees, o canal de atualização e o plugin do omp em `~/.atlas` são **mantidos** e listados (no Linux também o armazenamento WebKit do app, os relatórios de falha e o estado das janelas); `--purge` exclui todo o `~/.atlas` e esses itens também. `--dry-run` lista e sai. Uma etapa que falha é reportada e as outras ainda rodam. Quando um pacote de distro é dono do `atlas`, a lista nomeia o pacote e o comando de remoção dele (`sudo pacman -R …`, `sudo apt remove …`, `sudo dnf remove …`) e, após a sua confirmação, o roda como root; ele nunca exclui por conta própria os arquivos de um pacote. Não toca nas skills em `~/.agents/skills`. Detalhes: [Instalação](installation.md#desinstalar), seção sobre desinstalar.

## `atlas link` / `unlink`

Para trabalhar no próprio Atlas.

```text
atlas link [--dir <WORKSPACE>] [--no-build] [--desktop]
atlas unlink
```

O `link` compila o `atlas-cli` (a menos que haja `--no-build`), faz backup do `~/.atlas/bin/atlas` em `atlas.backup` e o substitui por um symlink para `<workspace>/target/debug/atlas`; a troca é um único rename, então um link que não pode ser criado (Windows sem o Modo de Desenvolvedor) deixa o binário de release onde estava, e um link deixado pendente por um `cargo clean` é só substituído. Rode dentro do repositório do Atlas ou passe `--dir`. A TUI mostra um selo `⚡ link dev` nesse modo. O `unlink` restaura o backup; sem backup, ele transforma o link em uma cópia simples do build de desenvolvimento, então o `atlas` continua funcionando (rode `atlas update` para uma versão de release). O `atlas install` deixa em paz um `atlas` linkado ou mais novo também.

`--desktop` também gera um `Atlas.app` de debug (`cargo tauri build --debug`) e faz de `/Applications/Atlas.app` um symlink para ele. Uma instalação real é movida antes para `~/.atlas/desktop/Atlas.app.backup`. O app mostra um selo **Dev build**, e as atualizações dele ficam pausadas. O `unlink` restaura o app também.
