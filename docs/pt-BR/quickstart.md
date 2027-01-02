---
title: "Quickstart"
description: "Do zero aos serviços do projeto rodando em cinco minutos."
source: quickstart.md
source_sha: "8683126bd6b4a9b8f5495cc263e246b8d9fd7d70"
translation: machine
---

# Quickstart

Você precisa do Atlas no seu `PATH` ([Instalação](installation.md)) e de um projeto com algo para rodar.

## 1. Criar o `atlas.yaml`

Na raiz do projeto:

```bash
atlas init
```

O Atlas detecta o tipo do projeto e escreve um `atlas.yaml` mínimo. Ele nunca sobrescreve um arquivo existente. Edite o arquivo para descrever o que você roda:

```yaml
# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json
name: myapp

services:
  database:             # sem command: gerenciado por fora (docker), só a porta é observada
    port: 54321

  api:
    command: bun run dev:api
    port: auto          # uma porta livre para esta cópia do projeto, passada em PORT
    health: http://localhost:${self.port}/health
    depends_on: [database]
    open_key: a         # aperte `a` no dashboard para abrir http://api.myapp.localhost:7980

  web:
    command: bun run dev:web
    port: auto
    env: { API_URL: "${api.url}" }
    depends_on: [api]
    open_key: w

infra:
  compose_file: docker-compose.yml   # `docker compose up -d` roda antes dos serviços da aplicação
```

Os números de porta são trabalho do Atlas, e cada serviço tem um nome: veja [URLs locais](local-urls.md). Confira o arquivo:

```bash
atlas config check                       # imprime OK, ou todos os erros de uma vez
```

Os erros de digitação aparecem antes de qualquer coisa iniciar: `services.web.helth: unknown field (did you mean 'health'?)`.

## 2. Rodar

```bash
atlas dev
```

Você ganha um dashboard com uma aba por serviço, logs combinados em **Tudo** e o estado dos serviços na barra lateral. Aperte `?` para ver as teclas, `/` para pesquisar nos logs e `q` para sair (todos os serviços são parados). Veja o [guia da TUI](tui.md).

Outras formas de rodar o mesmo ambiente:

| Comando | Uso |
|---|---|
| `atlas dev web` | inicia o `web` e o que ele tem em `depends_on`; o resto aparece como `fora` |
| `atlas dev --detach` | inicia em um runner em segundo plano e volta ao prompt; rode `atlas dev` para anexar e `atlas dev stop` para parar |
| `atlas dev --headless` | sem TUI, logs na saída padrão, ainda controlável por MCP |
| `atlas dev --ci` | inicia tudo, espera a saúde dos serviços, imprime JSON e sai com `0` ou `1` |
| `atlas dev --status` | imprime o estado de uma stack em execução (sai com `0` se está rodando, `3` se não) |

## 3. Ajustes por máquina

Crie o `atlas.local.yaml` ao lado do `atlas.yaml` e coloque-o no gitignore. Ele sobrescreve portas, desativa serviços ou pula a instalação de dependências em uma única máquina. Veja [Overrides locais](configuration.md#overrides-locais-atlaslocalyaml).

## 4. Conectar um agente de IA

```bash
atlas setup                        # detecta omp, Claude Code e Codex e mostra o que rodar
atlas setup claude-code --apply    # servidor MCP + skills + hooks
```

Reinicie o agente, abra-o no projeto e pergunte *"por que o api está falhando?"* ou *"reinicie o web e espere até ele ficar pronto"*. Veja [Configuração dos agentes](agents.md) e [MCP](mcp.md).

## 5. Experimentar o app desktop

```bash
atlas app
```

Adicione o projeto, aperte **Iniciar** e abra um terminal com ⌘T. Uma git worktree por tarefa, um agente em cada uma e a sua stack rodando ao lado do checkout principal: veja o [App desktop](desktop.md).

## 6. Um segundo agente, uma segunda stack

Crie uma git worktree, inicie um agente nela e peça para subir a stack. Com `port: auto` ela ganha portas próprias. Veja [Um ambiente por worktree](worktree-environments.md) para o banco de dados e outros arquivos ignorados.

## Em seguida

- [Conceitos](concepts.md): o vocabulário em uma página.
- [Configuração](configuration.md): condições de dependência, política de reinício, ações, profiles.
- [Runtime](runtime.md): o que acontece ao iniciar e ao sair.
