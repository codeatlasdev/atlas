---
title: "Conductor, Paseo, Orca e Claude Squad comparados"
description: "Conductor, Paseo, Orca, Vibe Kanban, Claude Squad e Atlas comparados: qual dá a cada agente de código as próprias portas e serviços rodando, com link para cada fonte."
source: comparison.md
source_sha: "a38b9b5ae64cd5fe3e4b9b851550f13bd9aa8849"
translation: machine
---

# Ferramentas que rodam vários agentes de código, comparadas

Vem do Conductor? Há uma [página para isso](conductor-alternative.md).

## Ferramentas de worktree para agentes

Muitas ferramentas dão a cada agente uma git worktree. Esta tabela é sobre o passo seguinte: rodar os serviços do seu projeto naquela worktree. Ela vem das páginas públicas de cada projeto, lidas em 2026-12-23. "Não encontrado" quer dizer que as páginas que lemos não descrevem isso, o que não prova que a ferramenta não tenha. Avise se alguma célula estiver errada.

| Ferramenta | Uma porta por worktree | Roda e observa serviços | Ordem de subida, saúde | O agente controla serviços |
|---|---|---|---|---|
| **Atlas** | `port: auto`, ou um offset nas worktrees criadas pelo Atlas | sim | `depends_on`, checagem de porta ou HTTP | MCP: status, logs, reinício, esperar ficar pronto |
| [Paseo](https://paseo.sh/docs/worktrees) | sim (`PASEO_PORT`) | sim (scripts do tipo `service` no `paseo.json`) | saúde: checagem TCP a cada 3 s; ordem não encontrada | MCP: [listar, iniciar e parar scripts](https://paseo.sh/docs/reference/mcp) |
| [Conductor](https://docs.conductor.build/core/scripts) | sim: dez portas (`CONDUCTOR_PORT`), em workspaces locais | roda seus comandos por um botão Run | não encontrado | não encontrado |
| [Claude Code](https://code.claude.com/docs/en/worktrees) | não encontrado | a CLI deixa o setup com você; o [app desktop](https://code.claude.com/docs/en/desktop) sobe dev servers e lê os logs (`.claude/launch.json`) | não encontrado | o app desktop, nos próprios servidores de preview |
| [App do Codex](https://learn.chatgpt.com/docs/environments/local-environment) | não encontrado | scripts de setup e ações que rodam no terminal do app | não encontrado | não encontrado |
| [Orca](https://orca.dev/docs/model/orca-yaml) | não encontrado | scripts de setup e de arquivamento, abas de terminal padrão | não encontrado | não encontrado |
| [Superset, hoje Paradev](https://docs.paradev.com/ports) | não: detecta as portas que os seus processos abrem | [scripts](https://docs.superset.sh/setup-teardown-scripts) de setup, run e teardown | não encontrado | não encontrado para serviços |
| [Vibe Kanban](https://github.com/BloopAI/vibe-kanban) | não encontrado | um dev server por workspace | não encontrado | não encontrado |
| [Claude Squad](https://github.com/smtg-ai/claude-squad) | não encontrado | não: worktrees e sessões tmux | não | não |

A empresa do Vibe Kanban [encerrou as atividades](https://vibekanban.com/blog/shutdown); o projeto segue como código aberto mantido pela comunidade.

Onde essas ferramentas estão na frente do Atlas: várias suportam mais agentes, têm muito mais usuários, e revisão e merge são o produto principal delas. O Atlas é uma opção quando o problema é o segundo agente não ter um app rodando só dele.

Você também pode usar o Atlas dentro delas: ele só precisa de uma worktree e do `atlas.yaml`.

## Executores de processos

Eles rodam bem uma stack. Não se propõem a rodar uma por agente. Com base na documentação de cada projeto, conferida em outubro de 2026. ✓ = embutido · parcial = em parte, ou por outro meio · ✗ = não.

| | **Atlas** | [process-compose](https://github.com/F1bonacc1/process-compose) | [mprocs / dekit](https://github.com/pvolok/mprocs) | [Overmind](https://github.com/DarthSim/overmind) | [Tilt](https://tilt.dev) | [Turborepo TUI](https://turborepo.com) |
|---|:-:|:-:|:-:|:-:|:-:|:-:|
| Um YAML para a stack inteira | ✓ | ✓ | ✓ | parcial (Procfile) | parcial (Starlark) | parcial (tarefas) |
| Infra do docker compose na mesma execução | ✓ | ✗ | ✗ | ✗ | ✓ | ✗ |
| Condições de dependência (healthy / completed / log ready) | ✓ | ✓ | parcial (log de pronto) | ✗ | ✓ | parcial (grafo de tarefas) |
| Política de reinício + backoff | ✓ | ✓ | ✓ | parcial (`-r`) | ✗ | ✗ |
| Busca nos logs com destaque + `n/N` | ✓ | ✓ | ✗ | ✗ | parcial (web) | ✗ |
| Formatação de log JSON | ✓ | ✓ | ✗ | ✗ | ✗ | ✗ |
| Atividade e erros por aba | ✓ | parcial (atividade) | ✗ | ✗ | ✓ (web) | ✗ |
| Suporte completo a mouse | ✓ | parcial | parcial | ✗ | ✓ (web) | parcial |
| Logs em disco com rotação | ✓ | ✓ | ✗ | ✗ | ✗ | parcial (`--log-file`) |
| Servidor MCP para agentes de IA | ✓ | ✓ | ✗ | ✗ | ✗ | parcial (AGENTS.md) |
| Validação de config com sugestão de correção | ✓ | ✗ | ✗ | ✗ | ✗ | ✗ |
| Seletor de dispositivo (iOS/Android) | ✓ | ✗ | ✗ | ✗ | ✗ | ✗ |
| Túnel SSH gerenciado | ✓ | ✗ | ✗ | ✗ | ✗ | ✗ |
| Ações com confirmação e pausa de serviços | ✓ | ✗ | ✗ | ✗ | parcial (botões) | ✗ |
| Desanexar e voltar depois | ✓ (`--detach`) | ✓ | ✓ (dekit) | ✓ (tmux) | ✓ | ✗ |
| App desktop nativo | ✓ (macOS, Linux, Windows) | ✗ | ✗ | ✗ | ✗ | ✗ |
| Reinício ao mudar arquivo | ✗ | ✓ | ✗ | ✗ | ✓ | ✓ (`watch`) |
| Escala de réplicas | ✗ | ✓ | ✗ | ✓ | ✗ | ✗ |
| Windows | ✓ | ✓ | ✓ | ✗ | ✓ | ✓ |

process-compose is the closest all-rounder and still wins on replicas. Tilt owns the k8s world. Atlas goes deepest on a bun/TS monorepo with Docker infra, mobile targets and AI agents in the loop, and is growing from there.
