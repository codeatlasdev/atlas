---
title: "Introdução"
description: "O que é o Atlas: um app para trabalhar com agentes de IA que escrevem código. Por onde começar."
source: introduction.md
source_sha: "373a45044976eb11d9b77c8cf2bd2dbd0a5cce2e"
translation: machine
---

# Introdução

O Atlas é um app gratuito e de código aberto para trabalhar com agentes de IA que escrevem código: Claude Code, Codex, omp e OpenCode. Peça com as suas palavras, veja o que cada agente está fazendo e decida o que entra no projeto.

- **Chat e agentes numa janela só.** Todos os agentes de um projeto ficam numa lista, e quem espera por você vem primeiro ([App desktop](desktop.md)).
- **Um trabalho não atropela o outro.** Cada tarefa pode rodar na própria git worktree, com portas próprias e a própria cópia do seu app rodando ([Um ambiente por worktree](worktree-environments.md)).
- **Quem decide é você.** Os agentes perguntam antes de ações arriscadas, com a frequência que você escolher ([Configuração dos agentes](agents.md)).
- **Agentes que ficam.** Um crewmate tem nome, memória e as próprias tarefas, no seu computador ou num servidor Linux seu ([Atlas Crew](crew.md)).
- **Pelo celular.** Responda e acompanhe o trabalho pelo Atlas Mobile, em teste ([Mobile](mobile.md)).

> **Status.** O Atlas é de código aberto (MIT ou Apache-2.0) e está em alfa. Disponível agora: macOS em Apple silicon, Windows 10/11 x64 e Linux x86_64 (a CLI, a TUI, o servidor MCP e o Atlas Desktop; [baixar](https://atlas.codeatlas.com.br/pt-br/download/)); crew servers em Linux x86_64 e aarch64. Em breve: desktops em Macs Intel, Windows em Arm e Linux em Arm.

## O seu projeto rodando

O Atlas também sobe os serviços do seu projeto. Um monorepo moderno precisa de Postgres, Redis, uma migration, uma API, um app web e um worker, iniciados na ordem certa, nas portas certas e reiniciados quando caem. As respostas de sempre são um monte de `sleep 10 && bun dev`, um `Procfile` sem health checks ou um README que ninguém lê.

Com o Atlas você descreve o grafo uma vez:

```yaml
name: myapp

infra:
  compose_file: docker-compose.yml

services:
  migrate:
    command: bun run db:migrate
    oneshot: true
  api:
    command: bun run dev:api
    port: auto
    health: http://localhost:${self.port}/health
    depends_on: { migrate: completed_successfully }
    restart: on_failure
  web:
    command: bun run dev:web
    port: auto
    env: { API_URL: "${api.url}" }
    depends_on: { api: healthy }
```

e roda `atlas dev`. O Postgres e o Redis sobem, a migration roda primeiro, a API espera até o `/health` responder, o app web espera a API, e os serviços instáveis reiniciam com backoff exponencial. Cada linha de log vai para o dashboard e para o `.logs/` em disco.

## O que vem na caixa

| Peça | O que faz | Leia |
|---|---|---|
| Runtime | Condições de dependência (`started`, `healthy`, `completed_successfully`, `log_ready`), política de reinício, limpeza de órfãos pelo PID exato, túnel SSH, ações com confirmação | [Runtime](runtime.md) |
| TUI | Uma aba por serviço, busca nos logs com regex, filtros de nível e de tempo, compactação de logs JSON, suporte a mouse, paleta de comandos | [TUI](tui.md) |
| Logs | Montagem de linhas que aguenta rajadas, buffers limitados, saltos entre erros e avisos, URLs e `path:line` clicáveis | [Logs](logs.md) |
| Atlas Crew | Crewmates no seu servidor Linux: modos de permissão, aprovações, automações (horários, GitHub, webhooks), Telegram, voz | [Atlas Crew](crew.md) |
| Desktop | Um space por projeto, uma worktree por tarefa, terminais persistentes, status e notificações dos agentes, revisão, PRs, navegador | [App desktop](desktop.md) |
| Terminal GPU | Renderizador Metal a 120 Hz, gráficos Kitty e sixel, ligaduras, integração com o shell | [Terminal GPU](terminal.md) |
| MCP | Status, logs, reinício, ações, esperar ficar pronto | [MCP](mcp.md) |
| Configuração dos agentes | `atlas setup omp\|claude-code\|codex` configura MCP, skills e hooks | [Configuração dos agentes](agents.md) |
| Deploy | Releases atômicas, condicionadas à saúde do serviço, com rollback automático | [Deploy](deploy.md) |

## Por onde começar

1. [Instale o Atlas](installation.md), abra o projeto e peça alguma coisa: [Primeiros passos](getting-started.md).
2. Para o Atlas subir os serviços do projeto, siga o [Quickstart](quickstart.md): `atlas init`, edite, `atlas dev`.
3. Passe os olhos em [Conceitos](concepts.md) para aprender o vocabulário (projetos, spaces, worktrees, serviços, ações, hostd).
4. Consulte a [Configuração](configuration.md) e a [referência da CLI](cli.md).

Algo quebrou? Veja [Solução de problemas](troubleshooting.md) e o [FAQ](faq.md). Quer mexer no próprio Atlas? Veja a [Arquitetura](architecture.md) e [Contribuir](contributing.md).
