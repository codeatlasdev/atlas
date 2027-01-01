---
title: "Ilustrações do desktop"
source: desktop-art.md
source_sha: "e780a0da136caff18ed28bef8fe16d0ffaf2db34"
translation: machine
---

# Ilustrações do desktop

Uma figura conta um estado: a pessoa sabe onde está mesmo com o texto coberto. Ela nunca empurra o trabalho para fora, e duas situações diferentes nunca dividem o mesmo desenho.

## O mundo

O Atlas é uma carta náutica do seu trabalho: globo, mapa, rota, porto, navio, luz e tripulação. A primeira abertura tem o mar, à noite ou de manhã, a introdução do Crew tem o navio. As figuras de estado são as anotações da carta: **a própria coisa** (uma pasta, um servidor, um crewmate, um sino), sobre o mar, com uma rota tracejada quando algo está a caminho ou era esperado de algum lugar.

| Parte | Significa |
|---|---|
| mar (duas ondas) | o chão de toda cena |
| rota tracejada | algo vem de outro lugar ou vai para outro lugar |
| cais | um lugar onde algo poderia atracar: ainda não há ninguém nem nada |
| contorno tracejado | a coisa não está ali |
| selo, embaixo à direita | como termina: `+` adicionar, visto feito, `?` desconhecido ou perdido, `!` quebrado, xis falhou |
| cabeça de crewmate | os agentes e o crew |

## Dois níveis

Os desenhos de linha abaixo são para lugares pequenos: painéis, cartões, linhas. Um estado que ocupa a tela inteira (`size="lg"`) pode ter uma **cena** (`art/big/`): 340 x 230, formas preenchidas, céu, terra e três planos de água (`Stage.svelte`), uma luz, o crew (`Mate.svelte`) e o navio onde fizerem sentido. A cena responde pelo estado sozinha, sem selo: um atracadouro vazio para nenhum agente, o navio separado do porto pela neblina para um servidor inalcançável. Há cenas para nenhum projeto, nenhum agente, pasta que sumiu, configuração quebrada, nenhum crew server, servidor que não responde, nada precisando de você, e atualização concluída ou com falha; os outros estados `lg` desenham o palco de linha. A cena cresce com a janela, de 220 a 350px de altura, e à luz do dia (tema claro) tem uma luz pálida e nenhuma estrela. As cores das cenas são misturas de tokens do tema; só o branco das velas e dos olhos e o calor de uma chama são fixos.

## Linha, forma, cor

- Desenho de linha, 1,75px que não escala com a figura, pontas e junções arredondadas. Formas simples e fechadas; o assunto cabe em uma caixa de 64 x 64 dentro de um palco de 160 x 112.
- Só cores do tema (`--ca-text-secondary`, `--ca-surface-raised`, `--ca-brand-main`, `--ca-semantic-*`), então claro, escuro e temas importados de editores funcionam sem arquivo próprio.
- Uma cor de estado por cena: destaque para começar algo, verde feito, âmbar desconhecido, vermelho falhou. A cor nunca diz sozinha: o símbolo do selo também diz.

## Três tamanhos

| `size` | Onde | Desenha |
|---|---|---|
| `lg` | uma tela inteira | o palco, até 248px |
| `md` (padrão) | um painel ou popover | o palco, até 184px |
| `sm` | uma linha, um cartão, uma linha de ajustes | a marca de 56px: só o assunto |

Um lugar mais estreito que 280px desenha a marca sozinho (container query), então um painel lateral de 260px nunca recebe uma cena espremida. A marca é outro desenho, não o grande reduzido.

## Movimento

Uma chegada quando o estado aparece (360ms no desenho de linha, 520ms na cena de tela inteira), depois parado. Nada fica em laço (uma figura em laço gasta CPU em uma tela ociosa, `docs/perf/linux-webkit-study.md`), e movimento reduzido mostra o quadro final. Os desenhos são baixados no primeiro uso.

## Como usar

```svelte
<EmptyState title={…} description={…}>
	{#snippet art()}<Art scene="folder-missing" size="lg" />{/snippet}
	{#snippet actions()}<Button>…</Button>{/snippet}
</EmptyState>
```

`Art` está em `apps/desktop/src/lib/art/Art.svelte`; as cenas em `scenes.ts`, as peças comuns em `parts.ts`. Uma cena nova precisa de um assunto próprio (`scenes.test.ts` falha em gêmeas). Uma lista vazia que não precisa de botão usa `ArtNote`. Um estado que não é um `EmptyState` coloca `Art` onde iria o ícone grande; em uma linha, dentro de uma caixa de 56px de largura.

Para adicionar uma: reuse uma cena quando a situação for a mesma; senão, adicione uma entrada em `scenes.ts` (o tom, o assunto, o mundo) com as peças de `parts.ts`. Uma cena de tela inteira também é um componente em `art/big/`, listado em `Art.svelte` (`WHOLE`) e em `ArtFill.svelte`.

A regra `empty-state-art` (`scripts/rules/run.ts`, rodada por `bun run rules`) acusa um `EmptyState` novo sem `art` em `apps/desktop/src`; quando ele não deve ter, diga o motivo logo acima: `<!-- art: none, <motivo> -->`. Ela lê só `EmptyState`: um estado montado à mão não é verificado.

## Nunca é desenhado

Manchas genéricas, pessoas de banco de imagens, brilho sem significado, emoji como enfeite, figura em um indicador de carregamento.

**Sem figura em telas cheias de trabalho**: terminal, editor, diff, linhas de log, cartões do quadro, listas com linhas. Ali o visual são os dados: rostos, barras, rotas, cores de estado.
