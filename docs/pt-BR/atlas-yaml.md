---
title: "O atlas.yaml em dez minutos"
description: "Como escrever um atlas.yaml: comece com o `atlas init` e veja ordem de subida, checagem de saúde, variáveis de ambiente, banco de dados, ações e o que um agente pode fazer. Exemplos prontos para copiar."
source: atlas-yaml.md
source_sha: "e8fe67d2412c49855fce5a0d02eb53545cde0b49"
translation: machine
---

# O atlas.yaml em dez minutos

O `atlas.yaml` diz como o seu projeto roda. Um comando sobe tudo na ordem certa, para você e para qualquer agente. Você não precisa dele para conversar com agentes no Atlas: ele serve para projetos que têm algo para rodar.

## 1. Deixe o Atlas escrever a primeira versão

```bash
atlas init --dry-run    # mostra o arquivo e não grava nada
atlas init              # grava
atlas config check      # diz OK, ou todos os erros de uma vez
```

Ele olha o `package.json`, os workspaces, o `go.work` e o arquivo compose. Sem um `atlas.yaml`, o `atlas dev` já roda o que detectar.

## 2. Um projeto pequeno completo

Uma API e um site, em que o site espera pela API:

```yaml
# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json
name: shop
primary: web

services:
  api:
    command: bun run dev:api
    port: auto
    health: http://localhost:${self.port}/health
    restart: on_failure

  web:
    command: bun run dev:web
    port: auto
    depends_on: { api: healthy }
    env:
      VITE_API_URL: ${api.url}
```

- `port: auto`: o Atlas escolhe uma porta livre para cada cópia do projeto e a passa em `PORT`.
- `${api.url}`: o endereço do `api` nesta cópia. Nunca escreva a porta dele na mão.
- `primary`: o serviço que responde em `shop.localhost`. Veja [URLs locais](local-urls.md).
- A primeira linha liga o autocompletar no editor.

Rode com `atlas dev`. Em segundo plano: `atlas dev --detach`.

## 3. Ordem de subida

O `depends_on` espera uma condição:

| Condição | Espera até |
|---|---|
| `healthy` | o outro serviço responder |
| `completed_successfully` | ele rodar e terminar bem: uma migração |
| `log_ready` | uma linha do log dele bater com o `ready_log` |
| `started` | ele ser iniciado |

```yaml
services:
  migrate:
    command: bun run db:migrate
    oneshot: true
  api:
    command: bun run dev:api
    port: auto
    depends_on: { migrate: completed_successfully }
```

## 4. Um banco de dados

**Um para todos**, do seu arquivo compose. A porta é fixa, porque o compose diz qual é:

```yaml
infra:
  compose_file: docker-compose.yml
services:
  db: { port: 54321 }     # no command: Atlas only waits for it
  api:
    command: bun run dev:api
    port: auto
    depends_on: { db: healthy }
```

**Um por cópia do projeto**, para um agente não mexer nos dados do outro: rode o banco como um serviço com `port: auto`. A receita está em [Um banco de dados por worktree](worktree-environments.md#um-banco-de-dados-por-worktree). O Atlas nunca copia um banco sozinho.

## 5. Variáveis e segredos

```yaml
env_files: [.env]           # given to every service; keep it out of git
services:
  api:
    command: bun run dev:api
    port: auto
    env: { LOG_LEVEL: debug }   # wins over .env
```

O que muda só no seu computador vai no `atlas.local.yaml`, também fora do git:

```yaml
services:
  api:
    env: { DEBUG: "1" }
```

## 6. Comandos que você repete

```yaml
actions:
  - key: c
    label: Run the checks
    command: bun run check
  - key: R
    label: Reset the local database
    command: bun run db:reset
    confirm: "This erases the local data. Continue?"
```

Você aperta a tecla no painel. Um agente também pode rodar as ações, e uma com `confirm` só depois do seu sim.

## 7. O que um agente pode fazer

Sem este bloco, um agente pode iniciar, parar e reiniciar serviços e rodar ações. Para ele só olhar:

```yaml
agents:
  control: deny
```

Ou serviço por serviço: [agents](configuration.md#agents).

## Erros comuns

| Escrito | Melhor |
|---|---|
| `port: 3000` | `port: auto`: uma porta fixa quebra a segunda cópia do projeto |
| `API_URL: http://localhost:3001` | `API_URL: ${api.url}` |
| `health: http://localhost:3000/health` | `health: http://localhost:${self.port}/health` |
| `sleep 10 && bun dev` | `depends_on: { api: healthy }` |
| `command: docker compose up` | `infra: { compose_file: … }`, ou `up -d` |
| `env_files` ou `agents` no `atlas.local.yaml` | só no `atlas.yaml` |

Depois de editar: `atlas config check` e então `atlas_reload` (um agente), ou inicie o `atlas dev` de novo. De onde vem um valor: `atlas config explain`.

Todos os campos, com tipo e padrão: [Configuração](configuration.md).
