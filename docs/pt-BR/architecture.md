---
title: "Arquitetura"
source: architecture.md
source_sha: "56fa55f9d90acc314170ffec120f2d6b2dbfaef5"
translation: machine
---

# Arquitetura

O Atlas é um workspace Rust mais um frontend SvelteKit. Esta página é para quem lê ou muda o código; para usar o Atlas, veja a [Introdução](introduction.md).

## Crates

Os crates, todos com `publish = false`, em um único workspace do Cargo (`cargo metadata --no-deps` é a fonte da verdade).

| Caminho | Crate | Papel | Depende de (workspace) |
|---|---|---|---|
| `crates/atlas-core` | `atlas-core` | tipos de domínio compartilhados, caminhos (`~/.atlas`), helpers de releases do GitHub | nenhum |
| `crates/atlas-config` | `atlas-config` | `atlas.yaml`: tipos, carga, validação, migração e JSON Schema; sem runtime, sem UI | `atlas-core`, `atlas-i18n` |
| `crates/atlas-deploy` | `atlas-deploy` | o `atlas deploy` como biblioteca, e o binário `atlas-deploy` para máquinas de CI (versão própria, releases `deploy-v*`) | `atlas-config`, `atlas-core`, `atlas-i18n` |
| `crates/atlas-host` | `atlas-host` | `atlas hostd`: PTYs, exec one-shot, acesso a arquivos e scrollback atrás de um socket unix, mais o cliente e o upgrade ao vivo; o estado dos agentes e o servidor de hooks deles; o gateway do Atlas Mobile (iroh) | `atlas-config`, `atlas-core`, `atlas-lsp`, `atlas-tui` |
| `crates/atlas-lsp` | `atlas-lsp` | language servers atrás do hostd: registro de servidores e detecção de raiz, instalador verificado (rust-analyzer, gopls, servidores npm, Node.js gerenciado), cliente JSON-RPC, gerenciador por raiz com desligamento por inatividade e reinício após crash | nenhum |
| `crates/atlas-term` | `atlas-term` | o terminal na GPU sem o Tauri: estado VT (sobre o `alacritty_terminal`), o renderizador wgpu/Metal, fontes, imagens inline, codificação de teclas | nenhum |
| `crates/atlas-tui` | `atlas-tui` | uma biblioteca: o runtime (manager, scheduler, health, supervisão de processos, logs), a TUI (ratatui), o runner, o socket de controle e o servidor MCP | `atlas-config`, `atlas-core` |
| `crates/atlas-skills` | `atlas-skills` | as skills de agente compiladas no binário e o instalador delas | `atlas-core` |
| `crates/atlas-cli` | `atlas-cli` | o binário `atlas`: parsing de argumentos (clap), todos os subcomandos, autoatualização, configuração de agentes | `atlas-config`, `atlas-core`, `atlas-deploy`, `atlas-host`, `atlas-skills`, `atlas-tui` |
| `crates/atlas-desktop` | `atlas-desktop` | o Atlas Desktop: o shell Tauri 2, worktrees, o navegador embutido, a bandeja, a ponte de debug | `atlas-config`, `atlas-core`, `atlas-host`, `atlas-tui` e, só no macOS, `atlas-term` |

```text
atlas-cli ──▶ atlas-tui ──▶ atlas-core
   ├────────▶ atlas-skills ─▶ atlas-core
   ├────────▶ atlas-host
   └────────▶ atlas-core
atlas-desktop ──▶ atlas-tui, atlas-core, atlas-host
              └─▶ atlas-term   (macOS only)
```

Outros diretórios de nível superior:

| Caminho | O quê |
|---|---|
| `apps/desktop` | o frontend do desktop (SvelteKit 3, com o `@codeatlasdev/ui`) |
| `apps/mobile` | o app Atlas Mobile (Flutter, iOS e Android); veja [docs/mobile.md](mobile.md) |
| `skills/` | skills em markdown, embutidas pelo `atlas-skills/build.rs` |
| `docs/` | estas docs; o site as renderiza diretamente |
| `site/` | o site (Astro); veja [O site](site.md) |
| `scripts/` | scripts de setup, release, smoke e apoio ao CI |
| `demo/` | a stack de demonstração (`atlas.yaml`, `demo.tape`) usada pelo `scripts/smoke.ts` e pelas imagens do site |
| `assets/` | a marca: o `logo.svg` é a fonte única do símbolo, `templates/` reúne os designs de ícone do app, bandeja e animados; todo o resto aqui é gerado por `scripts/icons.ts` ([Assets da marca](contributing.md#ativos-de-marca)) |
| `testdata/` | fixtures compartilhadas pelos testes em Rust e em TypeScript (níveis de log) |

O `atlas-cli` é o único crate que produz o binário `atlas`. Compilar só o `atlas-tui` dá uma biblioteca. O `atlas-desktop` e o `atlas-term` existem só no macOS: os `default-members` do workspace os deixam de fora, então um `cargo build`/`cargo test` simples funciona no Linux, e `--workspace` compila tudo em um Mac.

## Processos e sockets

```text
                           ┌──────────────────────────────┐
  you ── atlas dev ───────▶│ runner (services, scheduler, │◀── atlas mcp ◀── AI agent
  (TUI attaches)           │ health, disk logs)           │
  Atlas Desktop ──────────▶│ .logs/atlas.sock             │
                           └──────────────────────────────┘
                                          │ spawns (sh -c, setsid)
                                          ▼
                                   your services

  Atlas Desktop ──▶ atlas hostd ──▶ PTYs (terminals, agents), exec, fs, scrollback
                    ~/.atlas/hostd.sock
  atlas work|term|browser|file ──▶ ~/.atlas/desktop.sock ──▶ Atlas Desktop
  agent hooks ──▶ loopback HTTP server in Atlas Desktop (token per run)
```

| Endpoint | Servido por | Usado por |
|---|---|---|
| `<project>/.logs/atlas.sock` (0600; numa pasta funda demais para o caminho de um socket, um link para um em `~/.atlas/run/`) | o runner ou a TUI que controla o projeto | TUIs anexadas, Atlas Desktop, `atlas mcp`, `atlas dev stop` |
| `~/.atlas/hostd.sock` + `hostd.token` | `atlas hostd` | Atlas Desktop, `atlas term` sem o app |
| `~/.atlas/keeper.sock` (0600, só o mesmo usuário) | o guardião dos terminais | `atlas hostd` |
| `~/.atlas/desktop.sock` | Atlas Desktop | `atlas work`, `atlas term`, `atlas app browser`, `atlas app open` |
| `~/.atlas/desktop-debug.sock` | só builds de debug do Atlas Desktop | `atlas app debug …` |
| HTTP em loopback, `~/.atlas/desktop/hook-endpoint.env` | `atlas hostd` (`atlas_host::agents`) | `atlas hook`, a extensão `atlas-status` do omp |

### O runner

O `atlas-tui/src/runtime/manager` contém o `ServiceManager`: o scheduler (grafo de dependências e condições), o spawner, os health checks, a política de reinício, as ações, o túnel e o gravador de logs em disco. O mesmo manager controla a TUI, o runner em segundo plano (`--detach`), o `--headless` e o `--ci`. Uma TUI anexada roda um *espelho* do manager, alimentado pelo fluxo de eventos do runner em vez de iniciar qualquer coisa. O protocolo de comunicação está documentado em [Runtime › Runner e anexar](runtime.md#runner-e-anexar).

### MCP

O `atlas-tui/src/mcp` é um servidor MCP stdio escrito à mão (JSON-RPC 2.0). As ferramentas de leitura trabalham a partir dos arquivos em `.logs/` e do `atlas.yaml`; as ferramentas de controle passam pelo socket de controle. Veja [MCP](mcp.md).

### hostd

O `atlas hostd` sobrevive ao app, então os terminais continuam depois de você fechar, de um crash ou de uma atualização. Quem o executa é o gerenciador de serviços do sistema, não o app: um LaunchAgent (`~/Library/LaunchAgents/dev.atlas.hostd.plist`) no macOS, uma unidade `systemd --user` (`atlas-hostd.service`) no Linux. Só o hostd do seu próprio `~/.atlas`, iniciado por uma versão instalada, registra um; instâncias com `ATLAS_HOSTD_DIR`, outro `HOME`, um build de depuração, root e um servidor crew nunca registram (`ATLAS_HOSTD_SERVICE=0` desliga). Onde ele não pode ser registrado ou iniciado, o hostd é iniciado pelo cliente como antes e o `atlas doctor` diz por quê.

O processo do próprio job é o `atlas hostd --supervise`, que inicia o hostd e inicia outro quando ele morre. No macOS, onde o Atlas Desktop está instalado, o programa do job é o próprio executável do app (`atlas-desktop --supervise-hostd`, que não inicia nada do app): o macOS dá o que você permitiu ao Atlas (Acesso Total ao Disco, Documentos, Rede Local...) aos processos pelos quais esse executável é responsável, então o hostd e os terminais continuam com isso. Sem o app, é a CLI. Depois que o app é atualizado, o supervisor reinicia a partir do novo e a próxima atualização do hostd o move para baixo dele; terminais abertos antes da atualização passam a responder por si, como hoje depois que o app que os iniciou fecha. Uma atualização ao vivo troca o hostd por um filho do antigo, que continua no job; um hostd iniciado do jeito antigo entrega os terminais a um sucessor que o supervisor inicia, por meio do filho do antigo, que só os repassa.

| O que acontece | Terminais e seus programas | hostd | Test |
|---|---|---|---|
| O Atlas Desktop fecha, trava ou é morto | continuam | continua | `a_hostd_started_the_old_way_moves_into_the_service_and_keeps_its_terminal` (cliente morto, macOS) |
| Forçar Encerrar pelo Dock (macOS), com o hostd executado pelo launchd | continuam: o hostd está na coalizão do job, não na do app | continua | `a_hostd_started_the_old_way_moves_into_the_service_and_keeps_its_terminal` (coalizões); à mão |
| Forçar Encerrar pelo Dock, com um hostd que o launchd não executa | **acabam** | acaba | à mão |
| O hostd é atualizado | continuam | trocado ao vivo | `upgrade_hands_live_ptys_to_a_new_hostd_without_killing_the_program` |
| A atualização falha, ou o hostd ou o sucessor morre no meio dela | continuam | o antigo segue, ou um novo os pega de volta | `failed_upgrade_leaves_the_old_hostd_and_its_ptys_running`, `successor_dying_before_confirming_gives_the_ptys_back`, `kill_in_the_middle_of_a_live_upgrade_keeps_every_terminal` |
| O supervisor é morto | continuam | continua; o launchd ou o systemd inicia um novo supervisor | `the_service_restarts_a_killed_hostd_and_not_a_stopped_one` (macOS) |
| O hostd trava ou é morto (`kill -9`), macOS e Linux | continuam; o novo hostd os pega de volta; a saída lida e ainda não gravada se perde | um novo em até 12 s com o serviço; sem ele, quando um cliente pedir | `ten_crashes_in_a_row_cost_no_terminal`, `kill_9_of_hostd_keeps_20_terminals_and_loses_no_line_it_had_not_read` |
| O hostd trava, Windows | **acabam**; o histórico fica | um novo quando um cliente pedir | nenhum |
| O runtime do hostd para de responder | continuam | reinicia sozinho sob o supervisor, senão fica rodando | `a_stuck_hostd_under_the_supervisor_restarts_and_keeps_every_terminal`, `a_stuck_hostd_that_nothing_would_restart_is_left_running` |
| O hostd passa do limite de memória | continuam | descarta caches e registra | `a_silent_runtime_and_a_large_footprint_are_each_reported_once` |
| O hostd trava, é morto ou é atualizado enquanto o turno de um chat de projeto roda (macOS e Linux) | o motor continua; a conversa mostra cada linha uma vez | substituído | `kill_9_while_text_streams_keeps_every_engine_and_every_word_once`, `an_update_of_hostd_in_the_middle_of_a_turn_cuts_nothing` |
| O mesmo enquanto o turno de um crewmate roda (macOS e Linux) | o motor continua; a tarefa termina uma vez | substituído | `a_killed_hostd_takes_the_turn_up_again`, `an_update_leaves_the_turn_running`, `a_killed_hostd_takes_a_codex_turn_up_again`, `a_killed_hostd_takes_an_opencode_turn_up_again` |
| O guardião é morto, falha ou trava | continuam enquanto o hostd roda; o hostd inicia outro e lhe entrega os terminais (os códigos de saída ficam desconhecidos) | continua | `a_killed_keeper_is_said_and_replaced_and_the_terminals_stay_protected`, `a_hung_keeper_never_blocks_the_start_and_its_terminals_come_back` |
| O hostd e o guardião somem (queda de energia) | **acabam**; pasta, título, tamanho e tela voltam com um shell novo | o próximo restaura do disco | `ten_terminals_come_back_after_a_power_loss_with_folder_title_size_and_screen` |
| O disco está cheio ou a pasta não pode ser gravada | continuam; nada novo é salvo | continua e avisa | `a_folder_that_cannot_be_written_keeps_terminals_and_is_said_once_until_it_can` |
| O computador dorme e acorda | continuam | continua | à mão |
| O relógio é atrasado | continuam | mantém o limite de reinícios por hora | `a_clock_that_went_back_keeps_the_limit` |
| 50 terminais | continuam | o guardião continua pequeno e quieto | `a_keeper_stays_small_with_50_terminals_and_uses_no_cpu_when_quiet` |
| Um programa imprime sem parar | continuam | continua transmitindo | `a_client_that_never_reads_is_dropped_with_a_reason_and_can_reattach` |
| Um cliente para de ler | continuam; esse cliente é desligado e pode se ligar de novo | continua | `a_client_that_never_reads_does_not_freeze_the_keeper` |
| Um cliente lê uma sessão de 300 MB | continuam; eco abaixo de 50 ms (p99) | cresce menos de 50 MB | `measure_big_session` (toda noite) |
| `atlas hostd --stop`, ou 10 minutos ocioso | param com ele | fica parado até um cliente pedir | `the_service_restarts_a_killed_hostd_and_not_a_stopped_one` |
| Sair da sessão | **acabam**; são oferecidos de novo com o histórico | inicia de novo no próximo login | `after_a_stop_or_a_logout_the_terminals_are_offered_again`; à mão |
| Reiniciar o computador | **acabam**; são oferecidos de novo com o histórico | inicia de novo no próximo login | `a_pid_reused_after_a_reboot_is_neither_taken_for_the_terminal_nor_signalled`; à mão |

O `bun run hostd:faults` roda esses testes em pastas de hostd descartáveis e cobra os limites de `scripts/hostd-budgets.json` (`--long`, toda noite, soma repetições e as medições). Antes de cada versão, à mão, no macOS e no Linux: abra um terminal rodando `sleep 600` e então (1) ponha o computador para dormir por um minuto, acorde e confira que o mesmo processo continua; (2) saia da sessão e entre, e (3) reinicie, conferindo a cada vez que o `atlas term return` lista o terminal e não roda nada até você pedir. Os testes ficam em `crates/atlas-cli/tests/hostd/` e `crates/atlas-host/`; os de `service.rs` são só do macOS. As coalizões são lidas com `proc_pidinfo`; o Forçar Encerrar do Dock em si é conferido [à mão](desktop.md#conferir-um-forçar-encerrar). No Linux sem systemd e no Windows, o hostd é iniciado destacado: sobrevive ao app fechar ou travar; não foi verificado se o "Finalizar tarefa" do Gerenciador de Tarefas do Windows o encerra. No Linux sem lingering, os serviços do usuário acabam no último logout; o Atlas nunca muda essa configuração (`atlas hostd --check --json` mostra `service.linger`) e, a partir de um login que sobreviveria a eles (SSH), deixa o hostd destacado.

#### O hostd cuida de si mesmo

O hostd informa o que há de errado com ele e mantém os terminais funcionando. Quando para de responder por um minuto, ou passa do limite, ele se reinicia, mas só se isso não encerrar nenhum terminal (o guardião segura todos) e o supervisor do serviço iniciar o próximo; no máximo três vezes por hora.

| Problema | O que acontece |
|---|---|
| O `hostd.log` cresce | Ele guarda 4 MB no máximo; a parte anterior fica em `hostd.log.1`. Uma linha que se repete é escrita uma vez e depois contada. Um log já acima do limite é cortado na partida. |
| Um arquivo de estado está truncado ou com lixo | Ele é movido para `<arquivo>.corrupt-<ms>` e a última cópia boa (`<arquivo>.good`, com no máximo 5 minutos; a lista de celulares pareados é copiada a cada gravação) entra no lugar. Tokens e convites não ganham cópia; os arquivos de que o próprio leitor cuida (membros, segredos, Telegram, tokens de push) ficam com ele. A `key` do celular nunca é removida: sem uma cópia boa, a ligação com o celular fica desligada. |
| Crew, chat, celular ou servidores de linguagem entram em pânico ou não carregam | Essa parte fica desligada e os comandos dela respondem `hostd.part_off`. Os terminais funcionam. |
| 3 fins não limpos em 60 s | Só os terminais partem. As outras partes voltam uma de cada vez, com 30 s entre elas, o chat primeiro (num servidor de crew, a crew); aquela em que o hostd morrer fica desligada. |
| O hostd não consegue gravar na pasta dele (disco cheio, permissões) | Terminais e chats continuam, nada novo é salvo. Fica registrado uma vez, o app mostra, e some sozinho quando a gravação volta a funcionar (tentada a cada 10 s). |
| O runtime para de responder por 10 s | Uma amostra da pilha é salva em `hostd/stuck-<ms>.txt` (macOS e Linux). |
| O footprint passa de 512 MB | Os caches são descartados e isso fica registrado, e de novo em 2 GB. |
| O macOS encerra o login e o hostd continua (o servidor de janelas foi derrubado e ele abriu um novo login sozinho, ou um logout ao qual o hostd sobreviveu) | Nada do que foi iniciado no login antigo volta a abrir janelas, usar SSH ou assinar. O hostd passa sozinho para o novo, com todos os terminais abertos: o supervisor de lá inicia o sucessor dele, ou o primeiro processo do Atlas que se conecta. Um shell parado abre de novo na mesma pasta. Um programa ou agente continua, marcado com `login_over` no `pty_list`: o painel dele oferece abrir de novo, e `atlas term run -- <comando>` roda o que ele não consegue mais fazer dali (os hooks avisam o agente uma vez). O app só avisa embaixo de toda tela quando o hostd não conseguiu acompanhar em 20 s. |
| O Mac fica parado enquanto um agente, um chat ou um crewmate está em um turno | O hostd segura o repouso por inatividade (`caffeinate -i`), olha de novo a cada minuto e solta quando nada mais trabalha. A tela apaga e bloqueia como sempre, e fechar a tampa ou escolher Repouso ainda põe o Mac para dormir. |

O app diz qual parte está desligada na tela dela (Crew, um chat, as configurações do celular). Depois de um ciclo de falhas ela volta sozinha; fora disso, `atlas hostd --upgrade` a traz de volta com os terminais abertos.

Na partida seguinte o hostd conta como o anterior terminou: `clean`, `crash`, `signal` (encerrado por fora: `kill -9`, forçar o encerramento), `out_of_memory` (com quem ocupava a maior parte da memória, quando o registrador da máquina ou o sistema viu) ou `reboot`. O `atlas hostd --check --json` mostra isso em `last_end`, ao lado de `crash_loop`, `parts_off`, `damaged`, `stuck`, `memory` e `login_ended`; o `atlas doctor` e o cartão do app depois de uma falha dizem em palavras. Tudo fica em `hostd/care.json`, então continua disponível quando o hostd não está.

#### O guardião

Um só processo guardando todos os masters de PTY e todo o resto significava que um travamento do hostd encerrava todos os terminais. O **guardião** (`atlas __keeper --dir <dir>`, `atlas_host::keeper`) é o mesmo binário fazendo só isto: inicia os programas, fica com uma cópia de cada master e entrega outra ao hostd. A saída nunca passa por ele, então não há latência nem memória a mais por byte. É uma única thread dormindo em `poll`, sem runtime assíncrono, sem JSON e com limites fixos de quadro, e o protocolo é `spawn`, `park`, `list`, `take`, `signal`, `forget`, `wait`, `shut`, `replace` e `quit`, versionado para hostds mais antigos e mais novos conversarem com ele. Ele é o pai dos programas, então conhece os códigos de saída, inclusive dos que acabam enquanto o hostd está fora. Há um por pasta do hostd; o supervisor o inicia antes do hostd e, sem serviço, o hostd o inicia destacado.

- Ao iniciar, o hostd pede `list`, pega todos os masters e retoma a leitura e o histórico em `<id>.bin`. Espera no máximo alguns segundos: um guardião travado nunca bloqueia o início, os terminais dele são adotados quando responder e, enquanto isso, terminais novos começam sem ele (`atlas hostd --check --json` mostra `keeper.problem`, e o `atlas doctor` avisa).
- Um programa que fala por três pipes em vez de um pty (um protocolo de linhas) é guardado do mesmo jeito, com a saída de erro; `shut` fecha a cópia da entrada que o guardião tem, para que o fim da entrada chegue ao programa. Os chats de projeto e os turnos da equipe o usam (abaixo). Um programa em pipes não tem terminal pelo qual ser reencontrado: se nenhum hostd se conectar por um dia, o guardião o encerra junto com o grupo de processos. O que um leitor de pipes tinha lido e não escrito ao morrer se perde, pois pipes não repetem nada: os chats de projeto leem direto para um diário mapeado, de modo que a leitura fica registrada ao retornar; só um programa que escreve num arquivo em vez de um pipe não perde nada.

- Com o hostd fora ninguém lê, então o programa espera com o buffer do terminal cheio e continua quando o hostd volta.
- **Turnos da equipe.** O turno headless de um crewmate (claude, omp, codex ou opencode) é guardado do mesmo jeito (`crew::engine::held`): o guardião inicia o motor em pipes, e `crew/<id>/turns/` tem, ao lado da anotação do processo, `<task>.held` (o turno: pid, hora de início, boot, começo do turno, para o limite de tempo continuar contando, sessão, o segredo do turno e um resumo do que o crewmate pode fazer), `<task>.out` (a saída como foi lida, um arquivo mapeado), `<task>.applied` (até onde ela foi aplicada) e, no omp, `<task>.sent` (linhas de entrada a caminho e já entregues) e, no codex e no opencode, `<task>.gate` (que o portão se apresentou e cada chamada que ele permitiu, para o próximo hostd conferir o fluxo do motor contra a mesma contagem). Todos são 0600, nunca seguem um link, guardam segredos só como `*` e saem junto com o turno. A recuperação assume o turno de uma tarefa `running` antes de qualquer worker começar, pega a vaga nesse momento e não conta um reinício: a saída é lida de novo pelo parser do motor, sem escrever, dizer ou enviar nada das linhas já aplicadas (uma linha é marcada antes do que ela faz), e no omp as linhas que um hostd anterior escreveu são puladas. Uma permissão que o motor está esperando é pedida de novo com o mesmo pedido até o hostd voltar, e continua sendo o mesmo cartão. Uma atualização deixa esses turnos rodando.
  Ele só é assumido quando não há nenhuma dúvida. Um diário rasgado, um registro de outro formato, nenhum guardião, uma linha de entrada a caminho, um crewmate pausado ou arquivado, um orçamento esgotado, uma mudança de função, modo, política, concessão, segredo ou membro, ou uma conta removida encerram o motor primeiro e rodam a tarefa de novo, como depois de qualquer reinício. Um turno que estava sendo encerrado (o resultado da tarefa pode já ter saído) não roda de novo: a tarefa falha dizendo isso, com a resposta que tinha. Uma ferramenta deixada por um motor que terminou sem nenhum hostd no ar só é encerrada quando há prova de que é do turno (no macOS, pela pasta em que trabalha); senão fica rodando e isso vai para o log.
  Um crewmate que roda como usuário Linux próprio é iniciado pelo auxiliar de spawn, que é o pai do motor e entrega ao hostd uma ponta de um socket; o motor fica com a outra. O hostd dá ao guardião uma cópia da própria ponta e nada mais. O guardião roda como o usuário do hostd, não envia nada por ela, só a entrega ao próximo hostd e a fecha junto com o turno; sinais, a saída e o veredito de falta de memória continuam vindo do auxiliar, consultado pelo usuário da equipe como antes. Não há direito novo: o guardião não tem nada que o hostd não tivesse, e o motor não recebe descritor além do próprio stdio. O próximo hostd só assume o turno se o auxiliar disser que a sessão ainda é aquele processo (um auxiliar que reiniciou numera as sessões de novo) e nenhuma outra tarefa do crewmate estiver rodando; com um auxiliar antigo demais para dizer isso, ou com qualquer dúvida, o turno é encerrado e a tarefa roda de novo.

- **Chats de projeto.** O hostd inicia o motor de um chat no guardião, em pipes, e lê a saída direto para um arquivo mapeado na pasta do chat, de modo que o que saiu do pipe fica registrado, seja o que for que mate o hostd, e anota no mesmo diário o que a pessoa fez (mensagem, resposta, parar) e cada quadro para a entrada do motor com quanto dele foi enviado. O hostd seguinte reconstrói o driver a partir do diário, aplica só o que não foi aplicado, termina um quadro escrito pela metade de onde parou e continua lendo o mesmo pipe. O diário recomeça no fim de cada turno. Um arquivo de saída no lugar do pipe não perderia nada nem no instante da morte, mas exigiria sondagem ou eventos de arquivo (custo em repouso), mais um caminho de escrita no motor e não poderia ser cortado enquanto o motor escreve nele; o diário custa uma escrita por leitura. O que resta é uma morte entre uma escrita para o motor e a linha que registra quanto foi, a microssegundos uma da outra: esse trecho seria enviado duas vezes.

  O diário custa cerca de 5 ms na primeira palavra e 14 ms num turno de 400 linhas (medianas de cinco execuções alternadas num Mac de 12 núcleos carregado, build de debug), dos quais iniciar o motor pelo guardião é menos de 1 ms.

  | Na memória do hostd durante um turno | Como volta |
  |---|---|
  | Driver: números de pedido, chamadas em andamento, mensagem sendo transmitida, prompt pendente | estado no início do turno, depois o diário reaplicado |
  | Permissões e perguntas abertas | os pedidos do próprio motor no diário, com o mesmo id de cartão |
  | Mensagens enviadas ao turno e ainda não lidas, ajudantes e trabalho em segundo plano | o diário |
  | Texto da mensagem sendo escrita e quanto dele foi publicado | o diário e as linhas `chat_text` da conversa |
  | Parada pedida | o diário; o prazo recomeça |
  | Fila, rascunho, registro de envios, mensagem em execução | `record.json`, como antes |
  | Passagem para um terminal que espera o turno; temporizadores de ociosidade | o cliente pede de novo; os temporizadores recomeçam |

- **O que um travamento perde** é só o que o hostd tinha lido e ainda não tinha escrito em `<id>.bin`: o que chega depois de uma pausa de um milissegundo é escrito na hora, e de um programa que imprime sem parar a leitura escreve a cada 8 KiB ou quando ele faz uma pausa, então menos de 8 KiB e um `read` (1024 bytes no macOS, 16 KiB no Linux) por terminal. Encerrado à força 1500 vezes enquanto 20 terminais imprimiam uma linha a cada 50 ms (Linux), o hostd perdeu uma linha uma vez. Uma exceção: um histórico que passou de 4 MiB é reescrito com os últimos 2 MiB, e o que chega durante essa reescrita fica só na memória até ela terminar. No teste com 20 terminais imprimindo linhas numeradas, nenhuma linha se perdeu no macOS.
- A faxina de higiene trata o guardião como dono dos terminais que ele guarda, então um hostd novo não toma programas vivos por órfãos.
- Um hostd antigo sem guardião entrega os terminais como antes; o novo dá ao guardião uma cópia de cada master. Os códigos de saída deles ficam desconhecidos, pois não são filhos do guardião. Um guardião mais novo substitui o antigo no mesmo processo (`exec`), com filhos e códigos de saída.
- O macOS dá o que você permitiu ao Atlas aos processos pelos quais o app é responsável. Um guardião que sobrou de antes de uma atualização do app responde a um processo que não existe mais, então o hostd passa a iniciar os terminais ele mesmo e dá ao guardião uma cópia, até o guardião não ter nada rodando e ser substituído. Quando o app ou o processo do serviço do próprio hostd também não existe mais, nenhum dos dois tem mais permissão que o outro, e o guardião os inicia como sempre.
- O terminal de um tripulante que roda como outro usuário Linux é iniciado pelo auxiliar como antes e o guardião guarda uma cópia.
- **Windows** não tem guardião: um ConPTY não pode ser passado a outro processo como um descritor. Um travamento do hostd encerra os terminais, e o `--check --json` diz `keeper.problem: "unsupported"`. Veja o [estudo](../dev-notes/windows-keeper.md) (em inglês).

Depois de uma atualização do app, o daemon fica mais velho que o app; daemons com protocolo 2+ são trocados ao vivo (o novo processo recebe todos os masters de PTY por `SCM_RIGHTS`, junto com o estado das sessões e o lock). Detalhes em [Desktop › Arquitetura](desktop.md#arquitetura).

Os language servers também rodam dentro do hostd (`atlas-lsp`), então os editores em projetos por SSH ganham os mesmos recursos de IDE dos locais. Os comandos `lsp_*` abrem documentos e encaminham requisições LSP; diagnósticos, status e `workspace/applyEdit` voltam como pushes. Os servidores iniciam na primeira abertura de uma linguagem, são compartilhados por (servidor, raiz do projeto), param 5 minutos depois que o último documento fecha e reiniciam após um crash (no máximo 3 vezes por minuto). Um servidor que já está no `PATH` (rustup, `~/go/bin`) tem prioridade; senão, ele é baixado uma vez para `~/.atlas/lsp/<server>/<version>/`, com o checksum verificado (rust-analyzer das releases do GitHub, gopls por `go install`, o resto por npm com um Node.js gerenciado quando o do sistema falta ou é antigo demais). Logs: `~/.atlas/lsp/logs/<server>.log`. Um `upgrade` ao vivo não transfere os language servers: eles terminam junto com o daemon antigo, e o app reabre os documentos depois de reconectar.

### O terminal GPU

```text
program ─pty─▶ atlas hostd ──raw bytes──▶ reader task ─▶ Vt (alacritty_terminal + atlas scanner)
                                                              │ snapshot (Frame)
                                  native view over the pane ◀─┴─ render thread (wgpu / Metal)
```

Veja [Terminal GPU](terminal.md#arquitetura).

## O app desktop

O `crates/atlas-desktop` é um shell Tauri 2 com webviews filhas (a feature `unstable`), o que torna a janela principal multi-webview: as operações de janela usam `get_window("main")`, e a webview do próprio app é `get_webview("main")`. O frontend em `apps/desktop` é uma SPA SvelteKit; os stores dela (`workspace`, `worktrees`, `agents`, `browser`…) são a fonte única do estado da interface, e o lado Rust expõe comandos (`projects_list`, `stack_start`, `term_*`, …) por IPC do Tauri.

## O pipeline de logs

A saída dos serviços passa por três lugares que precisam concordar sobre o que é uma linha:

1. **Runtime em Rust** (`atlas-tui/src/runtime/logs.rs`, `logindex.rs`, `loglinks.rs`): o ring buffer, `LogLevel::detect` (tokens de palavra inteira `error|err|fatal|panic|warn|warning|trace|debug`, que não vêm depois de `/ . - _`), `strip_ansi`, links, pesquisa e saltos por nível. Alimenta a TUI e os logs em disco.
2. **IPC do desktop** (`atlas-desktop/src/live.rs`): transmite as entradas, com o nível do runner, para a webview.
3. **Frontend** (`apps/desktop/src/lib/logs.ts`, `ansi.ts`, `Logs.svelte`): mantém em buffer, filtra e renderiza. O `levelOf` segue a mesma regra de tokens de palavra, usada só quando um runner mais antigo não envia nível.

A regra de nível existe em Rust e em TypeScript, então as duas são testadas contra uma única tabela, `testdata/log-levels.json`. Mover a lógica de texto compartilhada para um único crate está no [roadmap](https://github.com/codeatlasdev/atlas/blob/main/ROADMAP.md).

## Dados em disco

Veja [Onde o Atlas mantém as coisas](concepts.md#onde-o-atlas-mantém-as-coisas) e [Arquivos em `.logs/`](runtime.md#arquivos-em-logs).

## Regras de segurança em que o código se apoia

Elas vêm de incidentes reais e são garantidas por testes; mantenha-as quando mudar o runtime:

- A limpeza de órfãos usa só o `.logs/.pids` e PIDs **exatos**. Ela nunca mata por porta (`lsof`) e nunca usa PIDs negativos (kills de grupo de processos).
- O Atlas nunca roda `docker compose down` nem reinicia o daemon do docker.
- Os filhos rodam com `setsid`, `stdin(null)` e `sh -c`.
- A TUI lê a entrada de um fluxo de eventos, renderiza só quando há mudança e nunca bloqueia a inicialização.
- Nada secreto é carregado no navegador embutido; os resultados do Modo design são lidos de volta com `eval_with_callback`.
