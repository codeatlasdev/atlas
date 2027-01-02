---
title: "Estados do chat da equipe"
source: crew-chat-states.md
source_sha: "10b0a45f3c0365de87e7a3bfa9ca43cce2ea4cd1"
translation: machine
---

# Estados do chat da equipe

O que uma pessoa pode encontrar no chat da equipe (atlas#1544): de onde vem cada estado, o que ele diz, o que dá para fazer e a cena da galeria que o desenha. As palavras são chaves de mensagem (`i18n/messages/`). As cenas são arquivos em `apps/desktop/gallery/scenes`; **falta** quer dizer que nenhuma o desenha.

Caminhos: `crew/` e `chat/` ficam em `apps/desktop/src/lib/`; `hostd/` é `crates/atlas-host/src/crew/`. O que segura uma tarefa enviada é decidido em um só lugar, `heldBy` em `crew/taskState.ts`; a conversa, o cabeçalho, a barra lateral e o quadro leem dali.

## 1. Antes

| Estado | Vem de | Palavras | Ação | Cena |
|---|---|---|---|---|
| Primeiro encontro | `crew/chat/CrewChat.svelte` `firstTasks` | `crew/chat/FirstTasks.svelte` | escolher a primeira tarefa | falta |
| Conversa vazia | `chat/Chat.svelte` sem turnos | sugestões | escolher uma ou escrever | `chat-next-empty` |
| Carregando o histórico | `CrewChat` `loading` | esqueleto | nenhuma | falta |
| O histórico falhou | `crew.tasksError` | `crew_conv_load_failed` | Tentar de novo | falta |
| Membro arquivado | `routes/(app)/CrewmateView.svelte` `status` | `crew_status_archived_placeholder` | nenhuma: a caixa é só leitura | falta |
| Equipe pausada | `CrewmateView.svelte` `status` | `crew_status_paused_placeholder` | escrever; espera | falta |
| Servidor fora do ar | `CrewChat` `online` | `chat_offline`, `crew_chat_header_server_offline` | só leitura | `chat-next-offline` (só a conversa) |
| Servidor antigo, sem eventos | `crew/chat/turns.ts` `fromSteps` | os passos registrados | como sempre | `chat-running` |

## 2. Enviando

| Estado | Vem de | Palavras | Ação | Cena |
|---|---|---|---|---|
| A caminho | `crew/chat/chat.svelte.ts` `pending` `sending` | `chat_sent_sending` | nenhuma | falta |
| Não enviada | `pending` `failed` | `chat_sent_failed` e o motivo | Tentar de novo, Editar | `chat-next-failed` |
| Sem confirmação (a engine morreu) | `TurnInput.cut` | `chat_sent_unconfirmed` | enviar de novo | `chat-next-cut-unconfirmed` |
| Servidor atualizando | `crew/workspace/updating.svelte.ts` | `crew_chat_waits_for_update` | esperar | falta |
| Imagens subindo | `pending` `sending` com `images` | as imagens, `chat_sent_sending` | nenhuma | falta |

## 3. Antes de começar

| Estado | Vem de | Palavras | Ação | Cena |
|---|---|---|---|---|
| Na fila | tarefa `state: queued` | `chat_stage_queued`, tempo desde o envio | editar, remover | falta |
| Atrás de outra tarefa | `hostd/runner/cleanup.rs` `say_held` (`stage.after`); senão a única tarefa rodando (`behindOf`) | `crew_side_next_in_line`, `crew_side_place` (uma linha sob a mensagem) | ver a outra, editar, remover | `chat-next-held` (a linha, sem os botões) |
| Encerrando a tarefa anterior | `StageCode::CleaningPrevious`, `cleanup.rs` `clean_up` | `chat_stage_cleaning_previous` | editar, remover | `chat-next-held` |
| Verificação da tarefa anterior | `StageCode::PreviousGate`, `clean_up` | `chat_stage_previous_gate` | editar, remover | falta |
| A anterior demora a fechar | `StageCode::CleanupStuck`, `stop_services` | `chat_stage_cleanup_stuck` | editar, remover | falta |
| Servidor cheio | `StageCode::ServerBusy`, `hostd/runner/slots.rs` `take` | `chat_stage_server_busy` | editar, remover | falta |
| Grupo cheio | `StageCode::GroupBusy`, `take` | `chat_stage_group_busy` | editar, remover | falta |
| Conferindo a engine | `StageCode::CheckingEngine`, `runner/mod.rs` `run_task` | `chat_starting` | Parar | `chat-next-first` |
| Buscando o projeto | `StageCode::GettingProject`, `runner/prompt.rs`; `task.preparing` | `chat_stage_getting_project`, `crew_chat_task_message_downloading_preparing` | editar, remover | falta |
| Preparando o espaço de trabalho | `StageCode::PreparingWorkspace`, `runner/conversation.rs`, `runner/pty.rs` | `chat_stage_preparing_workspace` | editar, remover | falta |
| Um passo de um hostd mais novo | `task.stage.code` desconhecido | `chat_stage_other` | editar, remover | falta |
| Início demorado | `crew/chat/ChatHeader.svelte`, `STILL_STARTING_MS` | `crew_nav_header_still_starting` | editar, remover; Parar quando já roda | falta |
| Engine não conectada | `crew.engine.needs_signin`, `not_installed` (`hostd/engine_login.rs`), dito quando a tarefa é pega | cartão de `crew/chat/engineSetup.ts` | entrar, instalar | `chat-next-finish-signed-out` (cartão do chat de projeto) |
| Conta no limite | `crew.engine.accounts_at_limit` (`hostd/runner/accounts.rs`) | `crew_accounts_task_stopped` | o cartão de contas | falta |
| Orçamento atingido | `hostd/runner/budget.rs`, `action.kind: budget` | `crew/budget.ts` `budgetTitle` | aumentar ou parar | falta |

## 4. Trabalhando

| Estado | Vem de | Palavras | Ação | Cena |
|---|---|---|---|---|
| Pensando | evento `reasoning` | `chat_thinking` | Parar | falta |
| Usando uma ferramenta | `tool_started`, `tool_ended` (`hostd/run_events.rs`) | `chat/words.ts` `callText` | Parar | `chat-next-working` |
| Escrevendo | `message` não fechada | `chat_writing` | Parar | falta |
| Provedor recusou, tentando de novo | `retrying` | `chat_retrying_in`, `chat_usage_limit` | Parar | `chat-next-retrying` |
| Silêncio longo | `stalled` (`hostd/runner/watchdog.rs`) | `chat_silent`, `chat_silent_engine` | abrir o terminal, Parar | `chat-next-silent` |
| Esperando um colega ou ajudante | `child`, `phase: waiting` `on: child` | `chat_waiting_for` | Parar | `chat-next-children` |
| Várias tarefas ao mesmo tempo | cada tarefa é um turno | a própria linha viva | por turno | falta |
| Mensagem enviada no meio | uma tarefa `queued`, fila de `chat/Composer.svelte` | `chat_sent_queued` | editar, remover | `chat-next-working` |
| Parando | `ChatState.isStopping` | `chat_stopping` | nenhuma | falta |

## 5. Esperando por você

| Estado | Vem de | Palavras | Ação | Cena |
|---|---|---|---|---|
| Aprovação | `approval_held`, `crewmate.pending_approval` | `chat_needs_approval` | permitir, negar | `crew-decision-approval` |
| Pergunta, escolha | `task.ask`, `action.kind: input`, `choose` | `chat_needs_answer`, a pergunta | responder | `crew-decision-question`, `chat-question` |
| Segredo, login, recusa e outros cartões | `state: waiting_action`, `task.action` | `crew/chat/TaskActionCard.svelte` | o que o cartão oferece | falta |
| Expirou | `crew.approval.expired`, `crew.card.expired` | `crew_live_failed_approval_expired`, `crew_live_failed_card_expired` | editar e reenviar | falta |
| Respondido em outro lugar ou por outra pessoa | `approval_resolved`, `crew.settledBy` | a linha do recibo | nenhuma | `crew-decision-elsewhere` |
| Este computador não pode responder | os escopos do aparelho | `crew.scopeReason` | responder em outro lugar | `crew-decision-locked` |

## 6. Depois

| Estado | Vem de | Palavras | Ação | Cena |
|---|---|---|---|---|
| Concluída | `state: done` | a resposta | copiar, continuar | `chat-done`, `chat-next-done` |
| Concluída sem nada a dizer | `done` sem resposta | `crew_chat_task_reply_done` | continuar | `chat-next-finish-nothing` |
| Resposta parcial | `TurnInput.cut` | o texto até ali | enviar de novo | `chat-next-cut` |
| Arquivos, capturas, pull request | `task.review`, `tool_ended.files`, `picture` | `crew/chat/TaskReview.svelte` | abrir | `chat-next-finish-checks`, `chat-next-pictures-done` |
| Falhou | `state: failed`, `error_code` | `crew/chat/taskOutcome.ts` `failureOf`; o texto da engine em Detalhes | tentar de novo, editar e reenviar | `chat-next-failed` |
| Estourou o tempo | `crew.engine.timeout`, `crew.budget.wall_time` | `crew_chat_engine_failed_timeout`, `crew_budget_task_wall_time` | tentar de novo | falta |
| Parada | `state: cancelled` | cabeçalho do turno | tentar de novo | `chat-next-stopped` |
| Conexão caiu e voltou | o `online` do servidor | `chat_offline` | nenhuma | `chat-next-offline` |
| Resposta longa, histórico longo | os turnos | como acima | buscar, rolar | `chat-next-answer`, `chat-next-long` |

## 7. Quem

| Estado | Vem de | Palavras | Ação | Cena |
|---|---|---|---|---|
| Só eu | uma pessoa no servidor | sem linha de autor | | `chat-done` |
| Chat compartilhado | `crew/chat/authors.ts` `isShared` | linhas de autor | | falta |
| Alguém de fora da equipe | `author.kind: end_user` | "nome (via app)" | | falta |
| Automação, Telegram, celular | `task.source` (`crew/chat/taskView.ts` `sourceLabel`) | `crew_chat_task_source_*` | | falta |
| Outro membro | `crew/delegation.ts` `delegatedByLine` | quem pediu | abrir | falta |

## 8. Como

A galeria deriva estes de cada cena (`apps/desktop/gallery/states.ts`), então não têm cena própria.

| Jeito de usar | Onde é tratado |
|---|---|
| Teclado | botões nativos; teclas de `chat/Composer.svelte` |
| Leitor de tela | região educada de `chat/Thread.svelte`, `role="log"` de `chat/Transcript.svelte` |
| Movimento reduzido | `prefers-reduced-motion` em `chat/MessageText.svelte`, `chat/Stage.svelte` |
| 1000 px e estreito, claro, tema importado | tokens de tema; estados da galeria |
| pt-BR | o catálogo de mensagens; `crew/taskState.test.ts` percorre estados e motivos nas duas línguas |
| Uma palavra de 45 letras | `chat-next-long-words` |
