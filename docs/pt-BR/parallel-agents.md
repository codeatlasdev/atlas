---
title: "Rodar vários agentes de código ao mesmo tempo"
description: "Como rodar vários agentes Claude Code ou Codex em paralelo no mesmo projeto: git worktrees na mão, o que quebra no segundo agente (portas, .env, banco) e como saber quem precisa de você."
source: parallel-agents.md
source_sha: "a1e826981b1c0e8bd0ddcfb6fe54cb9e3e39eb11"
translation: machine
---

# Rodar vários agentes Claude Code ou Codex ao mesmo tempo

Um agente numa pasta não dá trabalho. Com dois, eles mexem nos mesmos arquivos. Com três, você já não sabe qual terminou e qual espera por você. Esta página resolve isso primeiro na mão, só com o git, e depois com o Atlas.

## Na mão: uma git worktree por agente

Uma git worktree é uma segunda pasta do mesmo repositório, na própria branch. Agentes em worktrees diferentes não sobrescrevem o trabalho um do outro.

```bash
git worktree add ../shop-coupon -b coupon
git worktree add ../shop-checkout -b checkout

cd ../shop-coupon && claude      # primeiro terminal
cd ../shop-checkout && codex     # segundo terminal
```

Depois do merge de uma branch, remova a pasta dela:

```bash
git worktree remove ../shop-coupon
```

Para mudanças de texto e correções pequenas isso basta, e não custa nada.

## O que quebra no segundo agente

| O que você vê | Por quê | O que fazer |
|---|---|---|
| `EADDRINUSE`, ou o agente testa o app do outro | os dois sobem na mesma porta | dê uma porta a cada pasta |
| O app não sobe na pasta nova | o `.env` e outros arquivos fora do git não vão para uma worktree nova | copie ou crie um link |
| Um teste falha por causa dos dados do outro agente | os dois usam o mesmo banco | um banco por pasta ([como](worktree-environments.md#um-banco-de-dados-por-worktree)) |
| Módulos não encontrados | as dependências não vão para uma worktree nova | instale em cada pasta |
| Um agente esperou vinte minutos por um sim | ele perguntou numa janela que você não estava vendo | um lugar que lista quem espera |

## Com o Atlas

O [Atlas](introduction.md) é um app gratuito e de código aberto para macOS, Windows e Linux que cuida dessa lista.

- **Uma lista só de agentes.** Claude Code, Codex, omp e OpenCode juntos. Quem espera por você vem primeiro.
- **Uma worktree por tarefa**, criada para você, com as próprias portas.
- **O app rodando em cada uma.** Com um `atlas.yaml`, os serviços sobem em ordem, e o agente lê os logs e reinicia o que precisar sozinho ([Um ambiente por worktree](worktree-environments.md)).
- **Você aprova o que importa**, no computador ou no celular.

[Instale](installation.md), abra o seu projeto e peça a primeira coisa: [Primeiros passos](getting-started.md). Ele está em alpha: espere bugs.

## Quantos agentes valem a pena

Quantos você conseguir revisar. Agentes escrevem mais rápido do que a gente lê, então o limite costuma ser a sua atenção, não a máquina. Comece com duas tarefas que mexem em partes diferentes do projeto.
