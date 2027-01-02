---
title: "URLs locais sem número de porta"
description: "URLs sem porta no localhost: um nome para cada serviço (`http://api.shop.localhost`), o proxy local, portas automáticas, `${api.url}`, HTTPS, um celular no mesmo Wi-Fi e o que fazer quando a porta já está em uso."
source: local-urls.md
source_sha: "267b59156469daf89fe9db32dd1d71cddea66556"
translation: machine
---

# URLs locais sem número de porta

Todo serviço que o Atlas roda tem um nome que não muda: `http://api.shop.localhost`. Você nunca escolhe uma porta, decora uma, nem resolve conflito entre duas cópias do projeto.

```yaml
name: shop
primary: web
services:
  api:
    command: bun run dev:api
    port: auto
  web:
    command: bun run dev:web
    port: auto
    env:
      VITE_API_URL: ${api.url}
```

```bash
atlas dev --detach
atlas dev url web     # http://shop.localhost:7980
atlas dev url api     # http://api.shop.localhost:7980
```

Três coisas trabalham juntas: um **nome** para cada serviço, uma **porta** que o Atlas escolhe e um **proxy** que liga os dois.

## O nome

| Serviço | Endereço |
|---|---|
| qualquer serviço | `<service>.<project>.localhost` |
| o `primary` | `<project>.localhost` |
| numa git worktree chamada `coral` | `<service>.<project>--coral.localhost` |
| com `host: guide` | `guide.<project>.localhost` |

Duas cópias do projeto nunca têm o mesmo nome, então dois agentes podem testar ao mesmo tempo. Os navegadores mandam todo nome `*.localhost` para este computador: nada é escrito no `/etc/hosts`. Regras completas: [Hostnames](configuration.md#hostnames).

**Por que há um `:7980` no fim.** A porta 80 pede permissão especial na maioria dos sistemas, e o Atlas nunca pede `sudo`. Onde um usuário comum pode usar a porta 80, o endereço não leva número nenhum. Não adivinhe: `atlas dev url <service>` sempre mostra o certo. `ATLAS_PROXY_PORT` escolhe outra.

## A porta

`port: auto` reserva para cada cópia do projeto uma porta entre 20000 e 29999 e a mantém até a cópia ser apagada. O serviço a lê em `PORT`.

- Vite, Astro, Angular, Expo, Wrangler e outros que ignoram `PORT` recebem a opção certa quando o comando é uma chamada direta.
- Num comando composto (`cd web && vite`), escreva você: `cd web && vite --port ${self.port}`.
- Um servidor com variável própria: `port_env: API_PORT`.

Use um número fixo só quando algo de fora do Atlas precisa conhecê-lo, como um arquivo compose ou um redirecionamento de login. Detalhes: [Portas automáticas](configuration.md#portas-automáticas).

## Um serviço chamando outro

Nunca escreva a porta de outro serviço. Use uma referência, em `env:`, `command:`, `health:` ou `open_url:`:

| Escreva | Você recebe | Para |
|---|---|---|
| `${api.url}` | `http://api.shop.localhost:7980` | um navegador, um teste, uma pessoa |
| `${api.internal_url}` | `http://127.0.0.1:20441` | um servidor chamando outro |
| `${api.port}` | `20441` | uma string de conexão |
| `${self.port}` | a porta deste mesmo serviço | o `health:` ou as opções dele |

Todo serviço também recebe `ATLAS_URL_API`, `ATLAS_URL_WEB` e assim por diante. Um arquivo que ainda tem números: `atlas config migrate --dry-run` mostra o que mudaria; sem a opção, ele muda.

## O proxy

O `atlas dev` inicia um proxy para o computador inteiro e o encerra quando ninguém usa. Você não instala nem configura nada.

- **O hot reload funciona**: WebSockets passam.
- **Uma página aberta durante um reinício espera** o serviço, até 30 segundos, em vez de falhar.
- **Uma falha se explica**: a resposta diz qual serviço caiu, as últimas linhas do log dele e o que fazer. Programas recebem JSON; navegadores, uma página.
- **Um serviço pesado pode dormir**: `autostart: on_request` o inicia na primeira visita, e `idle_stop: 900` o para depois de 15 minutos sem uso.
- **As requisições ficam registradas** em `.logs/proxy-<service>.log`.
- `http://atlas.localhost:7980` lista tudo o que está sendo servido.

Para desligar, use `proxy: false` no `atlas.yaml`, ou `ATLAS_PROXY=0` em uma execução: os endereços voltam a ser `http://localhost:<port>`.

## HTTPS

```bash
atlas dev proxy trust
```

Rode uma vez por computador. Ele pede a sua senha, porque diz ao sistema para confiar num certificado feito neste computador e válido só para `localhost`. Daí em diante os endereços são `https://`. Um agente não pode fazer este passo por você.

## O seu celular, e pessoas de fora

- **Um celular no mesmo Wi-Fi:** `atlas dev proxy start --lan`, e abra `http://web-shop.local` no celular. Qualquer pessoa nessa rede também consegue abrir.
- **Um endereço público**, para um webhook ou um revisor: `atlas dev share web` dá um link `https://….trycloudflare.com` enquanto estiver rodando. Um agente só pode fazer isso quando o `atlas.yaml` tem `agents: { share: allow }`.

## Algo que o Atlas não roda

O painel de um contêiner, um Storybook que você iniciou na mão:

```yaml
routes:
  mailpit: 8025      # http://mailpit.shop.localhost:7980
```

Fora de um projeto: `atlas dev proxy alias storybook 6006`.

## Quando não funciona

| O que você vê | Por quê | Faça |
|---|---|---|
| `port 3000 held by PID …` ou `EADDRINUSE` | uma porta fixa, já ocupada | troque por `port: auto` |
| `atlas dev url` mostra `http://localhost:…` | nada está rodando, ou o proxy está desligado | `atlas dev --detach`, e procure `proxy: false` |
| `502` | o serviço não responde | leia a página: ela tem as últimas linhas do log |
| `404 not_found` do proxy | nenhum serviço tem esse nome | `atlas dev proxy status` lista os nomes |
| `508 loop_detected` | o servidor de dev repassa para outro serviço e mantém o nome antigo | `changeOrigin: true` na configuração de proxy dele |
| "Blocked request. This host is not allowed" | o servidor tem uma lista de nomes permitidos | permita `.localhost` nela |
| Um programa não encontra `*.localhost` | ele não resolve esses nomes como os navegadores | use `${api.internal_url}` |

Todos os comandos e opções: [`atlas dev proxy`](cli.md#atlas-dev-proxy).
