---
title: "Primeiros passos"
description: "Instale o Atlas, peça algo a um agente e deixe o Atlas rodar o seu projeto."
source: getting-started.md
source_sha: "f1d8ff6ac89b89f32c3abf9261dcf5acc972cf1b"
translation: machine
---

# Primeiros passos

Instale o app, abra o projeto e peça alguma coisa. Subir os serviços do projeto com o Atlas vem depois, e só se você quiser.

## 1. Instalar

Baixe o app na [página de download](https://atlas.codeatlas.com.br/pt-br/download/), para macOS, Windows e Linux. Você também precisa de um dos agentes no computador, com a sua conta conectada: Claude Code, Codex, omp ou OpenCode.

Prefere o terminal?

```bash
curl -fsSL https://atlas.codeatlas.com.br/install.sh | sh
atlas version
```

O instalador verifica o checksum da versão, coloca o `atlas` em `~/.atlas/bin` e configura o seu `PATH` (abra um novo shell depois). As versões prontas cobrem macOS em Apple silicon, Linux x86_64 e Windows x64. No Linux você também pode instalar um [.deb, .rpm, pacote Arch ou AppImage](installation.md#pacotes-para-linux), e no Windows você roda `irm https://atlas.codeatlas.com.br/install.ps1 | iex` no PowerShell ([Windows](installation.md#windows)). Instalação manual, atualizações e desinstalação: [Instalação](installation.md).

## 2. Pedir alguma coisa

Abra o Atlas. Na primeira vez, ele procura os seus projetos (ou você adiciona uma pasta) e pergunta qual agente os novos chats usam. Depois escreva o que você quer na caixa de mensagem, com as suas palavras. O agente trabalha, pergunta antes de ações arriscadas e mostra o que mudou. Veja o [App desktop](desktop.md).

## 3. Opcional: descrever a stack

O Atlas também sobe os serviços do projeto, na ordem certa, e fica de olho neles.

Na raiz do projeto:

```bash
atlas init                              # cria o atlas.yaml
```

```yaml
# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json
name: myapp

services:
  database:             # sem command: gerenciado por fora (docker), só a porta é observada
    port: 54321

  api:
    command: bun run dev:api
    port: auto          # uma porta livre para esta cópia do projeto
    health: http://localhost:${self.port}/health
    depends_on: [database]
    open_key: a         # abre http://api.myapp.localhost:7980

  web:
    command: bun run dev:web
    port: auto
    env: { API_URL: "${api.url}" }
    depends_on: [api]
    open_key: w

infra:
  compose_file: docker-compose.yml   # sobe antes dos serviços
```

O `atlas config check` valida o arquivo e mostra todos os erros de uma vez. Passo a passo: [O atlas.yaml em dez minutos](atlas-yaml.md).

## 4. Rodar

```bash
atlas dev
```

Uma aba por serviço, logs combinados em **Tudo** e o estado dos serviços na barra lateral. `?` mostra as teclas, `/` pesquisa nos logs e `q` sai e para tudo. Veja o [guia da TUI](tui.md).

Para deixar a stack rodando em segundo plano, use `atlas dev --detach`; depois, `atlas dev` anexa a TUI e `atlas dev stop` para tudo.

## Depois, uma por agente

Crie uma git worktree e inicie um agente nela: com `port: auto` ele roda a própria cópia da stack. Veja [Um ambiente por worktree](worktree-environments.md).

## Próximos passos

| Quero… | Leia |
|---|---|
| percorrer o fluxo completo com mais detalhes | [Quickstart](quickstart.md) |
| entender o vocabulário | [Conceitos](concepts.md) |
| usar o app nativo | [App desktop](desktop.md) |
| deixar um agente de IA ler logs e reiniciar serviços | [Configuração dos agentes](agents.md), [MCP](mcp.md) |
| achar uma flag ou um código de saída | [Referência da CLI](cli.md) |
| consertar algo que quebrou | [Solução de problemas](troubleshooting.md) |
