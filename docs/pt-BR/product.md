---
title: "O que é o Atlas"
source: product.md
source_sha: "e4efa3760a67f54b780f12166a10f7644c0f39d7"
translation: machine
---

# O que é o Atlas

O Atlas é a plataforma de desenvolvimento open source para equipes de pessoas e agentes. O **projeto** é o centro: é nele que pessoas e agentes autônomos dividem o objetivo, o trabalho, o que está rodando e o que foi aprendido, seja qual for o computador de cada um.

Esta página é a linha do produto. Ela é curta de propósito e ela decide: quando uma função, uma tela ou um comando não cabe aqui, quem muda é a função, não a página. A [Arquitetura](architecture.md) diz como o código é feito; esta página diz para que ele serve.

## As palavras

Uma palavra para cada coisa, a mesma no app, no celular, na CLI, na documentação e no código. Uma palavra nova começa por uma mudança nesta tabela.

| Palavra | O que é |
|---|---|
| **Projeto** | Um objetivo dividido por todos que estão nele. Em geral um repositório, às vezes vários. |
| **Participante** | Uma pessoa ou um crewmate. Os dois têm nome, recebem tarefas, conversam e são vistos trabalhando. |
| **Crewmate** | Um agente autônomo com nome, memória e trabalho próprios. Participa de um projeto ou de vários. |
| **Computador** | Tudo que roda o Atlas: um notebook, um desktop, um servidor. Um servidor é um computador que fica sempre ligado. |
| **Agente** | Uma execução de um agente de código: sempre para um participante, em um projeto, em um computador. |
| **Canal** | Uma conversa de uma pessoa com vários agentes de um projeto. |
| **Pasta** | Conversas e crewmates de um projeto que uma pessoa mantém juntos. Muda só como aparecem na lista; um grupo de crew aparece como uma pasta. |
| **Tarefa** | Uma coisa a fazer, na mão de um participante. |
| **Mensagem** | Palavras de um participante ou agente para outro, sobre um projeto ou uma tarefa. |

Uma worktree é uma pasta onde um agente trabalha. É um detalhe do agente, nunca o caminho para encontrá-lo.

## As quatro partes de um projeto

| Parte | O que ela responde |
|---|---|
| **Trabalho** | Qual é o objetivo, quem faz o quê agora, o que espera por mim? |
| **Participantes** | Quem está aqui, em qual computador, e o que pode fazer? |
| **Ambientes** | O que está rodando, onde, desde qual versão, e como eu mudo? |
| **Conhecimento** | Como fazemos as coisas aqui, e o que já decidimos? |

## As regras

1. **Toda mudança serve a uma parte.** Diga qual das quatro e para quem: uma pessoa, um crewmate ou um agente. Uma mudança que não serve a nenhuma não é feita, e uma função que não serve a nenhuma sai.
2. **O trabalho local e o autônomo são um mundo só.** O que uma pessoa faz no notebook e o que um crewmate faz no servidor aparecem no mesmo lugar, na mesma lista, com as mesmas palavras. Não existe um segundo app dentro do app.
3. **Onde algo roda é uma escolha, não outro produto.** Um crewmate ou um agente pode viver neste computador, em outro ou em um servidor. O lugar é um campo, nunca um caminho separado.
4. **Um de cada.** Uma lista do que espera por você, um registro de mensagens, um nome para cada projeto, um jeito de adicionar. Um segundo é defeito, mesmo quando os dois funcionam.
5. **Junte antes de acrescentar.** Uma parte nova usa o que já existe e é usada por ele. Se um crewmate, o celular ou a CLI não enxerga, não está pronta.
6. **Profundidade antes de quantidade.** Um caminho que funciona até o fim, com os estados vazio, de falha e sem conexão, vale mais que três que param no meio. "Em breve" não é uma função.
7. **O que a pessoa vê é verdade.** Um estado na tela vem do que aconteceu, nunca de uma lista fixa. Quando o Atlas não sabe, ele diz.
8. **O Bypass nunca pergunta.** No Bypass nenhuma ação espera permissão. Uma pergunta sobre uma decisão que é da pessoa continua bem-vinda.
9. **Privado até ser compartilhado.** Em um projeto privado a equipe vê o trabalho daquele projeto. Em um público, os agentes de uma pessoa são dela, e só aparece o que ela publica. Quando o Atlas não tem como saber, é privado.
10. **Seus computadores, seus dados.** Nenhuma conta e nenhum serviço central nosso fica entre os participantes.

## Antes de construir

Responda na issue ou no pull request, em uma frase cada:

- A qual parte de um projeto isso serve, e para quem?
- O que isso junta, e o que substitui ou remove?
- Como uma pessoa, um crewmate e um agente chegam até isso?
- O que alguém vê quando está vazio, quando falha e quando o outro computador está desligado?
