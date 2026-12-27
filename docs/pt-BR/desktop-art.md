---
title: "Ilustrações do desktop"
source: desktop-art.md
source_sha: "c196e347c4d7310c281f085b94d314726604143c"
translation: machine
---

# Ilustrações do desktop

Uma figura conta um estado: a pessoa sabe onde está mesmo com o texto coberto. Ela nunca empurra o trabalho para fora, e duas situações diferentes nunca dividem o mesmo desenho.

## O mundo

O Atlas é uma carta náutica do seu trabalho: globo, rota, porto, navio, luz e tripulação. A primeira abertura tem o globo, a introdução do Crew tem o navio. As figuras de estado são as anotações da carta: **a própria coisa** (uma pasta, um servidor, um crewmate, um sino), sobre o mar, com uma rota tracejada quando algo está a caminho ou era esperado de algum lugar.

| Parte | Significa |
|---|---|
| mar (duas ondas) | o chão de toda cena |
| rota tracejada | algo vem de outro lugar ou vai para outro lugar |
| cais | um lugar onde algo poderia atracar: ainda não há ninguém nem nada |
| contorno tracejado | a coisa não está ali |
| selo, embaixo à direita | como termina: `+` adicionar, visto feito, `?` desconhecido ou perdido, `!` quebrado, xis falhou |
| cabeça de crewmate | os agentes e o crew |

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

Um lugar mais estreito que 240px desenha a marca sozinho (container query), então um painel lateral de 260px nunca recebe uma cena espremida. A marca é outro desenho, não o grande reduzido.

## Movimento

Uma chegada de 360ms quando o estado aparece, depois parado. Nada fica em laço (uma figura em laço gasta CPU em uma tela ociosa, `docs/perf/linux-webkit-study.md`), e movimento reduzido mostra o quadro final. Os desenhos são baixados no primeiro uso.

## Como usar

```svelte
<EmptyState title={…} description={…}>
	{#snippet art()}<Art scene="folder-missing" size="lg" />{/snippet}
	{#snippet actions()}<Button>…</Button>{/snippet}
</EmptyState>
```

`Art` está em `apps/desktop/src/lib/art/Art.svelte`; as cenas em `scenes.ts`, as peças comuns em `parts.ts`. Uma cena nova precisa de um assunto próprio (`scenes.test.ts` falha em gêmeas). `bun run rules` acusa um `EmptyState` novo sem `art`; quando ele não deve ter, diga o motivo logo acima: `<!-- art: none, <motivo> -->`.

## Nunca é desenhado

Manchas genéricas, pessoas de banco de imagens, brilho sem significado, emoji como enfeite, figura em um indicador de carregamento.

**Sem figura em telas cheias de trabalho**: terminal, editor, diff, linhas de log, cartões do quadro, listas com linhas. Ali o visual são os dados: rostos, barras, rotas, cores de estado.
