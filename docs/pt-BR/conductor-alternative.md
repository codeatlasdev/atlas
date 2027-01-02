---
title: "Alternativa ao Conductor"
description: "Alternativa de código aberto ao Conductor para Windows, Linux e macOS: rode Claude Code e Codex lado a lado, cada tarefa com o próprio app rodando. O que muda, e quando o Conductor é a melhor escolha."
source: conductor-alternative.md
source_sha: "25634f8d362c8141af4c6628fa2883cb175c3b7f"
translation: machine
---

# Uma alternativa de código aberto ao Conductor

O [Conductor](https://www.conductor.build) é um app para Mac que roda agentes Claude Code, Codex e Cursor em paralelo, cada um no próprio workspace. O Atlas faz o mesmo tipo de trabalho também no Windows e no Linux, tem o código aberto e não pede conta.

Escrito pela equipe do Atlas, com base nas páginas públicas de cada produto, lidas em 2027-01-02. Avise se alguma linha estiver errada.

| | Atlas | Conductor |
|---|---|---|
| Roda em | macOS (Apple silicon), Windows x64, Linux x86_64 | [só macOS](https://www.conductor.build/docs/installation); Windows e Linux têm lista de espera |
| Agentes | Claude Code, Codex, omp, OpenCode | [Claude Code, Codex, Cursor](https://www.conductor.build/docs/installation) |
| Precisa para começar | um agente instalado | [GitHub e um agente](https://www.conductor.build/docs/installation) |
| Cada tarefa na própria cópia | uma git worktree | um workspace |
| Seu app rodando em cada cópia | os serviços sobem em ordem, com as próprias portas, checagem de saúde e logs que o agente lê ([como](worktree-environments.md)) | [os seus scripts](https://docs.conductor.build/core/scripts), com dez portas por workspace |
| Trabalho com o computador desligado | agentes num servidor Linux seu ([Atlas Crew](crew.md)) | [workspaces na nuvem](https://www.conductor.build/docs/reference/privacy) mantidos pelo Conductor |
| Dados de uso | [nenhum é coletado](https://github.com/codeatlasdev/atlas/blob/main/PRIVACY.md) | [análise de uso e registros de falha](https://www.conductor.build/docs/reference/privacy) |
| Código | aberto, MIT ou Apache-2.0 | não verificado |
| Maturidade | **alpha**: espere bugs e mudanças | em uso há mais tempo, por muito mais gente |

## Quando o Conductor é a melhor escolha

- Você só trabalha no Mac e quer o produto que mais gente já testou.
- O seu agente é o Cursor. O Atlas não tem chat com o Cursor.
- Você quer workspaces na nuvem mantidos por outra pessoa. No Atlas o servidor é seu, e a manutenção também.

## Quando o Atlas é

- Você usa **Windows ou Linux**, ou a sua equipe é mista.
- O seu projeto tem mais de um serviço, e o segundo agente nunca tem um app rodando para testar.
- Você quer agentes trabalhando à noite numa máquina sua.
- Você quer ler o código da ferramenta que roda os seus agentes.

## Outras alternativas

O [Paseo](https://paseo.sh), o [T3 Code](https://t3.codes) e o [Orca](https://orca.dev) têm o código aberto e também rodam nos três sistemas. A [comparação](comparison.md) diz o que cada um faz para rodar os seus serviços.

## Trazer um projeto

Não é preciso converter nada: os dois trabalham no seu repositório git.

1. No Conductor, faça commit do que quer manter. Cada workspace é uma branch.
2. [Instale o Atlas](installation.md) e abra nele o mesmo repositório.
3. Peça a próxima coisa: [Primeiros passos](getting-started.md).
4. Se você tinha um script de execução, o `atlas init` escreve um `atlas.yaml` com o que encontra no projeto ([Início rápido](quickstart.md)).
