---
title: "Um ambiente por worktree"
description: "Dê a cada agente de código o próprio app rodando: portas, ordem de subida, saúde, banco de dados e o que o agente pode chamar."
source: worktree-environments.md
source_sha: "fa83c0d5a358bf33712b1335e6bcec4bd5c9caec"
translation: machine
---

# Um ambiente por worktree

Dois agentes em duas worktrees não editam os arquivos um do outro. Ainda assim dividem um único app rodando, a menos que cada worktree suba o seu. O Atlas sobe os serviços do projeto uma vez por worktree.

## O que cada worktree ganha

| | Como |
|---|---|
| Código próprio | git worktree: `git worktree add`, Atlas Desktop, o app de celular ou o modo worktree do próprio agente |
| Portas próprias | `port: auto`, ou um offset de porta nas worktrees criadas pelo Atlas |
| Ordem de subida | `depends_on`: `started`, `healthy`, `completed_successfully`, `log_ready` |
| Saúde | a porta, ou uma URL HTTP em `health:` |
| Logs | `.logs/<service>.log` dentro da worktree |
| Controle para o agente | o [servidor MCP](mcp.md), que age na worktree onde o agente foi iniciado |

Faça commit do `atlas.yaml`. Uma worktree nova só tem arquivos commitados.

## Portas

`port: auto` reserva para cada checkout uma porta própria e a mantém até a worktree ser apagada. Funciona seja qual for a forma de criar a worktree. O `atlas init` grava isso nos pacotes de workspace cujo script não nomeia porta. Veja [Portas automáticas](configuration.md#portas-automáticas).

Uma `port: 3000` fixa é o mesmo número em toda worktree, então a segunda stack falha com `port 3000 held by PID …`. As worktrees criadas pelo Atlas Desktop ou pelo app de celular são a exceção: cada uma ganha um offset (100, 200, …) somado às portas fixas, também quando um agente sobe a stack de um terminal.

Nos dois casos, não escreva um número de porta dentro de um comando ou endereço. Use `${self.port}` e `${api.url}`:

```yaml
name: myapp

services:
  api:
    command: bun run dev
    port: auto
    health: http://localhost:${self.port}/health
    restart: on_failure
  web:
    command: bun run dev
    port: auto
    env: { API_URL: "${api.url}" }
    depends_on: { api: healthy }
```

`restart` é `no` se você não definir: sem `on_failure`, um serviço que cai continua caído.

## Um banco de dados por worktree

O Atlas não copia banco de dados. O que acontece com um arquivo compose em `infra:`:

- **Arquivo compose na raiz do repositório.** Cada worktree é um projeto compose próprio (o compose usa o nome da pasta), mas a porta publicada é a mesma. A segunda stack marca o banco como `failed` e diz qual contêiner ficou sem porta. Numa worktree criada pelo Atlas, o offset também muda a porta que o Atlas espera, e o arquivo compose não acompanha, então o banco fica `failed` ali também.
- **Arquivo compose numa subpasta** (`infra/compose.yml`). O compose chama o projeto de todo checkout de `infra`, então todas as worktrees dividem um contêiner e um banco. Uma migration rodada numa worktree muda o que as outras veem.

Para um banco próprio em cada worktree, rode o banco como serviço:

```yaml
services:
  db:
    command: docker rm -f myapp-db-$(basename "$PWD") >/dev/null 2>&1; docker run --init --rm --name myapp-db-$(basename "$PWD") -p ${self.port}:5432 -e POSTGRES_PASSWORD=dev postgres:alpine
    port: auto
    ready_log: listening on IPv4 address
  api:
    command: bun run dev
    env: { DATABASE_URL: "postgres://postgres:dev@localhost:${db.port}/postgres" }
    depends_on: { db: healthy }
```

Esse banco começa vazio a cada subida: acrescente um serviço de migration entre `db` e `api`, ou um volume com nome por worktree para manter os dados. O `command` usa `sh`, então esta forma vale para macOS e Linux.

## Arquivos que o git não leva

Arquivos `.env` e outros ignorados não aparecem numa worktree nova. As worktrees criadas pelo Atlas Desktop ou pelo app de celular podem ligá-los ou copiá-los com [`worktree.shared`](configuration.md#worktree). Com git puro, copie você ou use a opção do seu agente para isso.

## O que o agente chama

Conecte o agente uma vez com `atlas setup claude-code --apply` (ou `codex`, `omp`; veja [Configuração dos agentes](agents.md)).

| Ferramenta | Faz |
|---|---|
| `atlas_up` | sobe a stack desta worktree em segundo plano e devolve estado, porta e URL de cada serviço |
| `atlas_status` | o mesmo, a qualquer momento |
| `atlas_logs`, `atlas_logs_search` | lê os logs desta worktree |
| `atlas_restart_service` | reinicia um serviço |
| `atlas_wait_ready` | espera os serviços estarem rodando e saudáveis |

Nenhuma ferramenta derruba a stack inteira: quem faz isso é você, com `atlas dev stop` na worktree. [`agents:`](configuration.md#agents) no `atlas.yaml` limita o que um agente pode controlar.

## O que ele não faz

Não é uma sandbox. Toda stack roda na sua máquina, com o seu usuário, a sua rede e os seus contêineres. Duas stacks usam o dobro de memória.
