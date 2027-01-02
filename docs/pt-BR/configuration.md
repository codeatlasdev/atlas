---
title: "Configuração"
description: "Referência do atlas.yaml: todos os campos com tipo e padrão, atlas.local.yaml, validação e o JSON Schema."
source: configuration.md
source_sha: "d1e38ef086b4534d16f426d67f1be476e472599c"
translation: machine
---

# Configuração: `atlas.yaml`

Todos os campos. Para escrever o primeiro arquivo, comece por [O atlas.yaml em dez minutos](atlas-yaml.md); para nomes no lugar de números de porta, [URLs locais](local-urls.md).

O `atlas.yaml` é opcional. O Atlas procura o arquivo no diretório em que você o executa (`atlas dev --dir <path>` para apontar outro); o `atlas.local.yaml` ao lado dele é mesclado por cima, para overrides por máquina. Sem um `atlas.yaml`, veja [Sem atlas.yaml](#sem-atlasyaml-config-detectada).

Conteúdo: [Nível superior](#campos-de-nível-superior) · [services](#services) · [depends_on](#depends_on) · [política de reinício](#política-de-reinício) · [profiles](#profiles) · [infra](#infra) · [tunnel](#tunnel) · [actions](#actions) · [mobile](#mobile) · [env_files](#env_files) · [overrides locais](#overrides-locais-atlaslocalyaml) · [validação](#validação) · [JSON Schema](#json-schema-autocompletar-no-editor) · [exemplo completo](#exemplo-completo)

Chaves desconhecidas são erros em qualquer profundidade (com uma dica "did you mean"), então um erro de digitação nunca passa em silêncio sem fazer nada.

## Sem atlas.yaml: config detectada

`atlas dev` (TUI, `--detach`, `--headless`, `--ci`), `atlas dev stop`, `atlas mcp` e o Atlas Desktop funcionam numa pasta sem `atlas.yaml`. O Atlas monta a config em memória a partir do que encontra, a mesma que o `atlas init` escreveria:

| Encontrado | Serviços |
|---|---|
| `package.json` | todo script chamado `dev`, `dev:*`, `start`, `start:*` ou que contenha `serve` (comando = o corpo do script, porta de `--port N` / `PORT=N` quando presente, senão [`port: auto`](#portas-automáticas)) |
| um workspace (`workspaces` do `package.json`, `pnpm-workspace.yaml`; turbo, nx e afins rodam por cima destes) | um serviço por pacote com script `dev` (senão `start`), com o nome do pacote sem o escopo (`@shop/web` → `web`), rodando na pasta dele (`dir: apps/web`, `<gerenciador de pacotes> run dev`) com `port: auto`, a menos que o script diga uma porta; o `dev` da raiz (`turbo dev`) não vira serviço. O app de frontend (Next, Astro, Vite + React/Vue/Svelte…; `web`, `app`, `site` primeiro) é o [`primary`](#hostnames). Uma chave do `.env.example` de um pacote que aponta para outro serviço, pela porta (`http://localhost:4000`) ou pelo nome (`API_URL`, `VITE_API_URL`, `NEXT_PUBLIC_API_URL`), vira `${api.url}` no `env:` dele |
| `go.work` | um serviço `go run .` por módulo usado que tenha um `package main`, rodando na pasta dele |
| um arquivo compose na raiz | oferecido como `infra.compose_file`, comentado: subir contêineres é decisão sua |
| um pacote do workspace cujo script `dev` é `docker compose [-f <arquivo>] up` | não é um serviço: o arquivo dele é o `infra.compose_file`, e cada serviço do compose que publica uma porta é um serviço sem comando |
| exemplos de env em um workspace | portas fixas: o `PORT` de um pacote; o `<SERVIÇO>_URL` da raiz em localhost, `APP_URL` para o principal, e `PORT` quando exatamente um app não é frontend |
| `pyproject.toml` / `requirements.txt`, `Cargo.toml`, `go.mod` | o comando de execução usual da linguagem, quando um é detectado |
| nada | nenhum serviço: a stack começa vazia, e `atlas -- <cmd>` adiciona [serviços ad hoc](cli.md#atlas----cmd) a ela |

Toda execução com config detectada imprime uma linha, por exemplo `sem atlas.yaml: usando a config detectada (serviços: dev); salve com atlas init`. **Nada é gravado implicitamente**; `atlas init` (ou "Salvar como atlas.yaml" no Atlas Desktop) grava exatamente o que foi detectado, e a partir daí o arquivo é a fonte da verdade. O `atlas.local.yaml` continua se aplicando por cima de uma config detectada, e um `atlas.yaml` que existe nunca é substituído pela detecção (um arquivo quebrado é um erro, não um fallback). `atlas config check` e `atlas deploy` ainda exigem um arquivo de verdade.

## Campos de nível superior

| Campo | Tipo | Padrão | Descrição |
|---|---|---|---|
| `name` | string | **obrigatório** | Nome do projeto (aparece na TUI, é usado nos logs copiados, é devolvido pelo MCP). |
| `services` | map | **obrigatório** | Nome do serviço → [definição do serviço](#services). A ordem no arquivo não importa; o Atlas ordena por `depends_on`. |
| `proxy` | bool | `true` | `false` mantém o projeto fora do [proxy local](local-urls.md): as URLs continuam `http://localhost:<port>`. `ATLAS_PROXY=0` faz isso em uma execução. |
| `primary` | nome de serviço | o único serviço com `port` | O serviço que recebe o hostname puro do projeto. Veja [Hostnames](#hostnames). |
| `routes` | mapa | `{}` | Backends HTTP que o Atlas não roda mas deve nomear: `mailpit: 8025`. Veja [routes](#routes). |
| `pre_command` | string | detecção automática | Comando de shell executado em segundo plano antes de o dashboard precisar das dependências. Veja [pre_command](#pre_command). |
| `pre_command_when` | `always` \| `lockfile` | `always` com um `pre_command`; `lockfile` na detecção automática | Quando o `pre_command` roda. Veja [pre_command](#pre_command). |
| `profiles` | map | `{}` | Grupos nomeados de serviços para `atlas dev --profile NAME`. Veja [profiles](#profiles). |
| `infra` | objeto | nenhum | Arquivo [Docker compose](#infra) iniciado antes dos serviços do app. |
| `tunnel` | objeto | nenhum | [Túnel SSH](#tunnel) aberto na inicialização e supervisionado. |
| `actions` | lista | `[]` | [Comandos personalizados ligados a teclas](#actions). |
| `env_files` | lista de strings | `[]` | [Arquivos dotenv](#env_files) injetados em todo serviço e ação. |
| `mobile` | objeto | `{}` | [Configurações de iOS/Android](#mobile) para ações com `platform:` (normalmente no `atlas.local.yaml`). |
| `deploy` | objeto | nenhum | Motor de release do `atlas deploy`. Veja [deploy.md](deploy.md). |
| `affected` | objeto | nenhum | O que uma mudança afeta, para a ferramenta MCP [`atlas_affected`](mcp.md#atlas_affected): um `command` de plugin ou `rules` declaradas. Veja [affected](#affected). |
| `worktree` | objeto | nenhum | O que uma worktree nova recebe: arquivos para ligar ou copiar, e a preparação dela. Veja [worktree](#worktree). |
| `land` | objeto | `how: ready` | Como o `atlas work land` encerra uma mudança provada. Veja [land](#land). |
| `agents` | objeto | tudo permitido | O que agentes de IA podem fazer pelas [ferramentas de controle do MCP](#agents). `agents: { control: deny }` os deixa só com leitura. |

### pre_command

O Atlas o executa na raiz do projeto (por `sh -c`). Se ele roda numa determinada partida depende de [`pre_command_when`](#pre_command_when) (abaixo). A lógica é a mesma em todos os modos:

- **TUI** (`atlas dev`): em segundo plano enquanto o dashboard abre; os serviços do app esperam ele terminar para começar (a infra sobe enquanto isso). Um toast "Dependências instaladas" no sucesso; na falha, um toast de erro `O pre_command falhou: exit N: <last stderr line>` e os serviços começam mesmo assim (eles falham com os próprios erros se as dependências estiverem mesmo faltando).
- **`--headless`**: roda **antes** de qualquer serviço começar; o sucesso imprime `dependências instaladas`, a falha vai para o log (`O pre_command falhou: …`) e a inicialização continua.
- **`--ci`**: roda **antes** de qualquer serviço começar; uma falha aborta a execução com código de saída `1` e o JSON `{"ok": false, "reason": "pre_command failed: exit N: …", "services": []}`.

- **Omitido**: detecção automática, só para projetos JS (precisa existir um `package.json`; projetos Rust e Go nunca o executam). Se `node_modules` não existe, ou um lockfile (`bun.lock`, `pnpm-lock.yaml`, `yarn.lock`, `package-lock.json`) é mais novo que `node_modules/.atlas-installed` (ou que o próprio `node_modules`), o Atlas roda `bun install`, `pnpm install --frozen-lockfile`, `yarn install --frozen-lockfile` ou `npm ci`, escolhido pelo lockfile que existe (bun, pnpm, yarn, senão npm).
- **String não vazia**: roda esse comando no lugar do detectado automaticamente. Por padrão (`pre_command_when: always`) ele roda em **toda** partida, então `pre_command: bun install` faz o que você espera mesmo com o `node_modules` em dia. Com `pre_command_when: lockfile`, roda só sob a checagem de defasagem acima (o seu comando então precisa criar o `node_modules`, ou roda de novo em toda partida).
- **`""`** (string vazia): nunca instala. Típico no `atlas.local.yaml` quando você mesmo gerencia as dependências. Nem "Executar agora" o executa.

#### pre_command_when

- `always` (padrão quando `pre_command` é uma string não vazia): roda em toda partida.
- `lockfile`: roda só quando `node_modules` não existe ou um lockfile é mais novo que `node_modules/.atlas-installed`.
- O instalador detectado automaticamente (sem `pre_command`) **sempre** usa `lockfile`, diga o que este campo disser: o `npm ci` apaga o `node_modules`, então nunca é executado sem condição.
- Pode ser sobrescrito no `atlas.local.yaml` (substitui o valor base).

#### Saída e "Run now"

Toda execução que de fato roda grava stdout+stderr combinados em `.logs/setup.log` (primeira linha `$ <command>`, última linha `exit status: N`; truncado por execução) e o estado dela em `.logs/setup.json` (`{"state": "running" | "ok" | "failed", "command", "started_at", "finished_at", "reason"}`). Uma execução pulada pela condição deixa os dois arquivos intactos. O Atlas Desktop mostra o comando, o agendamento, o último status e a saída numa seção **Setup** da visão geral do projeto, com um botão **Executar agora** que roda o comando uma vez, qualquer que seja o `pre_command_when`.

## services

```yaml
services:
  database:                 # no command: externally managed
    port: 5432

  api:
    command: air
    dir: apps/api           # optional working directory (relative to project root)
    port: auto
    health: http://localhost:${self.port}/health
    depends_on: [database]
    env: { LOG_LEVEL: debug }
    open_key: a
    critical: true
    critical_help: "Run `bun run db:up` and retry"
```

| Campo | Tipo | Padrão | Descrição |
|---|---|---|---|
| `command` | string | nenhum | Comando de shell, executado como `sh -c "<command>"` na raiz do projeto (ou em `dir`), então `cd`, `&&`, pipes e redirecionamentos funcionam. **Omitido = gerenciado por fora** (docker, um serviço do sistema): o Atlas nunca o inicia e só observa a `port` dele. |
| `dir` | string | raiz do projeto | Diretório de trabalho, relativo à raiz do projeto. |
| `port` | integer (u16) ou `auto` | nenhum | Porta TCP. `auto`: o Atlas dá a este checkout uma porta só dele, veja [Portas automáticas](#portas-automáticas). Usada para sondar prontidão e saúde (um serviço que escuta em `127.0.0.1` **ou** em `::1` conta como no ar: um servidor ligado a `localhost` usa a família que o host resolve primeiro), mostrada na barra lateral, injetada no processo filho como `PORT` e alvo padrão de `open_key`. |
| `health` | string | nenhum | URL HTTP(S) usada como sonda de saúde no lugar da checagem simples da porta. O Atlas envia um `GET` de verdade (timeout de 2 s, redirecionamentos não seguidos): **2xx e 3xx são saudáveis**; 4xx/5xx, timeouts e erros de conexão não são. `https://` funciona. |
| `ready_log` | regex | nenhum | Uma linha de stdout/stderr (sem ANSI) que case com esta regex do Rust marca o serviço como pronto. Ela substitui a sonda de porta/health (liveness) desse serviço e satisfaz os dependentes `log_ready`; uma sonda `ready:` continua rodando, com o caminho `http:` relativo resolvido pela `port` do serviço. Precisa ser uma regex válida. |
| `depends_on` | lista ou map | nenhum | Condição de partida, veja [depends_on](#depends_on). |
| `restart` | `no` \| `on_failure` \| `always` | `no` | Veja [política de reinício](#política-de-reinício). |
| `max_restarts` | integer | `5` | Reinícios consecutivos antes de desistir (`Failed`). `0` = ilimitado. |
| `oneshot` | bool | `false` | O comando é uma tarefa que termina (migration, seed). Sair com `0` é sucesso (`stopped`, exibido como `done`), não uma falha. Implícito quando algum dependente usa `completed_successfully`. |
| `start_timeout` | segundos | `60` | Quanto tempo o serviço pode ficar em `starting` (porta, `health` ou `ready_log` não satisfeitos). Quando o prazo acaba, o serviço é marcado como `failed` com uma dica que diz o que ele esperava (`start timeout: nothing accepted connections on :3001 (127.0.0.1 or ::1) within 60s. Check the service listens on that port, or raise start_timeout`) e, com `critical: true`, dispara o alerta crítico. O processo **não** é encerrado: se a porta abrir ou a linha do `ready_log` chegar com atraso, o serviço vira `running` e a falha é limpa. Até lá, a barra lateral mostra `waiting for :3001 (12s)` / `waiting for ready_log (12s)`. `0` desativa o timeout. |
| `autostart` | bool ou `on_request` | `true` | `on_request` = também não inicia no boot (precisa de uma `port`); a primeira requisição ao nome dele pelo [proxy local](cli.md#atlas-dev-proxy) o inicia, e essa requisição (e as outras do mesmo carregamento de página) espera por ele. Um serviço que alguém parou continua parado; um que caiu não é reiniciado por uma requisição. `false` = não inicia no boot; o serviço fica `stopped` até você iniciá-lo pelo menu do serviço (`m`), pela paleta de comandos ou pelo MCP (`atlas_start_service`), ou nomeá-lo na linha de comando (`atlas dev lab`, ou por `--profile`; um serviço lazy puxado só como dependência ainda espera). O início não espera o `depends_on`. `atlas config check` avisa quando um serviço com autostart depende de um que não tem (ele espera até aquele ser iniciado, ou requisitado no caso de `on_request`). |
| `idle_stop` | segundos | nenhum | Com `autostart: on_request` (senão é um erro de configuração): para o serviço de novo depois de tanto tempo sem requisição pelo proxy, então um serviço pouco usado devolve a memória; a próxima requisição o inicia. A última requisição é o horário da linha no [log de requisições](cli.md#atlas-dev-proxy), e uma requisição em andamento conta enquanto durar: uma resposta demorada, um stream ou um WebSocket aberto (HMR) mantém o serviço de pé; ele nunca é parado enquanto outro serviço rodando depende dele (chamadas entre serviços não passam pelo proxy), e uma linha no log dele diz por que parou. |
| `critical` | bool | `false` | Quando o serviço está `Failed`, a barra lateral mostra uma entrada **PROBLEMAS** bloqueante com a última linha de log do serviço. |
| `critical_help` | string | nenhum | Dica mostrada sob esse alerta (só faz sentido com `critical: true`). |
| `enabled` | bool | `true` | `false` ignora o serviço por completo. Usado sobretudo a partir do `atlas.local.yaml`. |
| `env` | map string→string | `{}` | Variáveis de ambiente extras só para este serviço. |
| `open_key` | um caractere | nenhum | Tecla do dashboard que abre o serviço no navegador. |
| `port_env` | string | nenhum | Outra variável que também recebe a porta, para servidores que não leem `PORT` (`port_env: SERVER_PORT` no Laravel). `PORT` continua definida. |
| `open_url` | string | o endereço do serviço: o [nome](local-urls.md) dele enquanto o proxy serve o projeto, senão `http://localhost:<port>` | URL aberta por `open_key` no lugar da padrão. |
| `host` | string | o nome do serviço | Substitui o nome do serviço no seu [hostname](#hostnames): `host: www` gera `www.shop.localhost`. |
| `hide_logs` | bool | não definido | `true`: sem aba própria para este serviço, e as linhas dele ficam fora da aba **Tudo**. Não definido: um serviço com `command` tem aba; um sem (um container) só ganha aba depois que falha, para mostrar o motivo. `false` sempre dá uma aba. Os logs continuam gravados em `.logs/<name>.log`. |
| `lock_file` | string | nenhum | Caminho (relativo à raiz do projeto) de um arquivo JSON com `{"pid": N}`, por exemplo `apps/ai/.mastra/dev.lock`. O Atlas limpa locks obsoletos antes de o serviço iniciar, veja [lock files](runtime.md#arquivos-de-lock-lock_file). |
| `max_memory` | tamanho (`512M`, `4G`) | nenhum | Teto rígido de memória para toda a árvore de processos do serviço. O Atlas mede memória e CPU a cada 5 s (no macOS, o physical footprint, com páginas comprimidas incluídas, como no Activity Monitor); acima do teto por duas medições seguidas, `on_memory_max` decide: `restart` (padrão) reinicia com um alerta e, depois de 3 reinícios numa execução, para o serviço e o marca como failed; `notify` só alerta. Uma proteção contra dev servers com vazamento. Veja [Memória](#memória). O uso aparece por serviço no Atlas Desktop e em `atlas_status` (`mem_mb`, `cpu`). |
| `memory_warn` | tamanho (`512M`, `1.5GB`) | nenhum | Orçamento suave, abaixo de `max_memory`: acima dele por duas medições seguidas, o serviço passa a `degraded` com o motivo (`using 2.1 GB, over memory_warn 1.5 GB`) e nada é encerrado. Veja [Memória](#memória). |
| `on_memory_max` | `restart` \| `notify` | `restart` | O que o Atlas faz quando o serviço continua acima de `max_memory`: `restart` (limitado a 3 por execução, depois `failed`) ou `notify` (um alerta, o serviço continua rodando e fica `degraded`). |
| `health_timeout` | segundos | `2` | Quanto tempo uma sonda de liveness (o `GET` de `health`, ou a conexão TCP a `port`) pode levar antes de contar como falha. Veja [Saúde e prontidão](#saúde-e-prontidão). |
| `failure_threshold` | integer | `3` | Falhas de liveness seguidas, com o processo vivo e depois de ele ter respondido uma vez, antes de o serviço virar `unhealthy`. `0` é tratado como `1`. |
| `ready` | objeto | nenhum | Sonda de readiness, separada da liveness: `http` (caminho ou URL) com um `status` opcional, ou um `command`, mais `timeout`. Enquanto a liveness passa mas esta falha, o serviço fica `degraded`. Veja [Saúde e prontidão](#saúde-e-prontidão). |
| `on_unhealthy` | `notify` \| `restart` | `notify` | O que o Atlas faz quando o serviço vira `unhealthy`: `notify` mostra o estado, levanta um alerta e mantém o contexto do log; `restart` também o reinicia (mesmo orçamento e mesmos atrasos de `max_restarts`). |
| `remote` | objeto | nenhum | O serviço roda em outra máquina; o Atlas encaminha a `port` local até lá por SSH em vez de rodá-lo. `ssh` (um host de `~/.ssh/config` ou `user@host`), `port` (onde o serviço escuta daquele lado), `host` (padrão `localhost`, visto do host SSH). Exige `port`, exclui `command`. Veja [Serviços remotos](#serviços-remotos). |

Observações:

- **Serviços sem comando** (serviços de "infra") com uma `port` são sondados depois de `docker compose up -d`: o Atlas espera até 30 s a porta aceitar conexões e então marca o serviço como `running` ou `failed`. Um serviço sem comando e sem porta nunca é sondado.
- **Ambiente** de um serviço iniciado, da menor para a maior precedência: ambiente herdado < os endereços dos serviços do projeto (`ATLAS_URL_*`, `ATLAS_INTERNAL_URL_*`) < [`env_files`](#env_files) < o `env:` do serviço < variáveis que o Atlas injeta (`PORT` quando `port` está definida, `FORCE_COLOR=1`, `BROWSER=none`; `NO_COLOR` é removida). O stdin é `/dev/null`.
- **Readiness** sem `ready_log`: um `GET` bem-sucedido na URL de `health`, senão uma conexão TCP a `port`, senão o processo estar vivo. Um serviço com endereço web (`open_url` em `http(s)`, ou `open_key`) e sem `health` também precisa **responder** na porta antes de ficar `running`: o Atlas envia `GET /` e qualquer status vale, assim como o servidor fechar a conexão (um servidor só HTTPS, um banco, gRPC). Uma porta que aceita e fica muda, como a de um dev server ainda compilando a primeira página, mantém o serviço em `starting` com esse motivo; o `start_timeout` não o marca como falho. Um comando sem porta, sem health e sem `ready_log` fica `running` depois de ficar vivo por **2 segundos** (um processo que cai dentro dessa janela, por exemplo num loop de reinício, nunca fica verde e nunca satisfaz um dependente `healthy`). `atlas config check` imprime um `warning:` não fatal (o código de saída continua `0`) quando uma dependência `healthy` aponta para um serviço assim.
- Todo comando de serviço recebe o `DOCKER_HOST` que o Atlas detectou (OrbStack, rootless ou o socket do sistema), a menos que `DOCKER_HOST` ou `DOCKER_CONTEXT` já esteja definido. No Windows o Atlas não define nenhum.
- **Parar** primeiro pede que o serviço saia (`SIGTERM`; Ctrl+Break no Windows, que o Node informa como `SIGBREAK`) e encerra o que sobrar depois de uma pequena espera, inclusive, no Windows, programas cujo processo pai já saiu.
- Os valores de `open_key` e de `key` das ações não podem colidir com as [teclas embutidas](tui.md#atalhos-de-teclado) nem entre si; `atlas config check` rejeita conflitos.

### Saúde e prontidão

Duas perguntas separadas, duas configurações separadas:

- **Liveness** (está respondendo?) é a sonda da URL `health` ou de `port`. Cada sonda espera `health_timeout` segundos (padrão `2`). Depois que o serviço respondeu pelo menos uma vez, `failure_threshold` falhas seguidas (padrão `3`) com o processo ainda vivo o tornam `unhealthy`. Uma única resposta zera a contagem, e as falhas antes da primeira resposta nunca contam (a partida é assunto do [`start_timeout`](#services)). Um serviço com `ready_log` não é sondado pela porta.
- **Readiness** (está pronto para uso?) é a sonda opcional `ready:`, executada **só enquanto a liveness passa** (os endpoints de um serviço travado também dariam timeout, e `unhealthy` já diz isso). Ela roda a cada tick de saúde (1 s) até passar pela primeira vez, e a cada tick de novo depois de um reinício, de uma falha de liveness ou de uma falha dela mesma; depois que passou, roda a cada **20 segundos**, para que um servidor de desenvolvimento não renderize uma página por segundo durante toda a vida do serviço (a liveness cobre o resto). Um serviço sem `ready:` se comporta como antes.

```yaml
services:
  api:
    command: bun run dev:api
    port: 24310
    health: http://localhost:24310/health     # liveness
    health_timeout: 2                         # seconds per probe (default 2)
    failure_threshold: 3                      # misses in a row before `unhealthy` (default 3)
    on_unhealthy: restart                     # notify (default) | restart
    ready:                                    # readiness
      http: /ready                            # path on the service `port`, or a full http(s):// URL
      status: 200                             # optional; default: any 2xx
      timeout: 5                              # seconds per probe (default 5)
  worker:
    command: bun run dev:worker
    ready:
      command: ./scripts/queue-ready.sh       # sh -c in the service `dir`; exit 0 = ready
```

| Campo de `ready` | Tipo | Padrão | Descrição |
|---|---|---|---|
| `http` | string | nenhum | Um caminho (`/ready`), resolvido contra a `port` do serviço no endereço de loopback em que ele escuta (`127.0.0.1`, senão `::1`), ou uma URL `http://` / `https://` completa. Um caminho puro sem `port` no serviço reporta `ready http '/ready' needs the service port`. |
| `status` | integer | qualquer `2xx` | Código de status exato esperado de `http`. Qualquer outro código é uma falha (`GET /ready → 503 (expected 200)`). |
| `command` | string | nenhum | Comando de shell executado com `sh -c` no `dir` do serviço (raiz do projeto quando não definido), stdin `/dev/null`; sair com `0` = pronto. Uma falha reporta o código de saída e a última linha não vazia do stderr. |
| `timeout` | segundos | `5` | Quanto tempo uma sonda de readiness pode levar (`` `cmd` timed out after 5s `` para um comando). |

Defina **exatamente um** entre `http` e `command`; `atlas config check` rejeita os dois ou nenhum. Chaves desconhecidas em `ready` são erros, como em todo lugar.

Qual é o veredito para um serviço com processo vivo:

| Liveness | `ready` / log | Estado |
|---|---|---|
| responde | passa (ou nenhuma configurada), sem erro repetido | `running` |
| responde | a sonda `ready` falha | `degraded`, motivo `ready probe failed: <error>` |
| responde | a mesma linha de erro 3 vezes em 60 s (números, timestamps, UUIDs e ids hex normalizados, então `timeout after 31ms` e `timeout after 87ms` contam como um) | `degraded`, motivo `repeating error: <line>` |
| falha, menos de `failure_threshold` vezes | | sem mudança (o hot restart de um dev server fecha a porta por um instante) |
| falha `failure_threshold` vezes seguidas depois de responder uma vez | | `unhealthy` |

`unhealthy` vence `degraded`, e uma sonda `ready` com falha vence uma linha de log repetida (ela traz o erro do próprio endpoint). `degraded` some sozinho quando a sonda volta a passar ou o erro para de se repetir; `unhealthy` some quando o serviço volta a responder. `unhealthy` é para um processo **vivo**: um processo que sai fica `failed`, como antes, e um serviço que nunca esteve saudável continua `starting`. Conceitos: [Estados do serviço](concepts.md#serviço). Detalhes de execução: [Estados de saúde](runtime.md#unhealthy-e-degraded).

### Memória

O Atlas mede a memória da árvore de processos inteira de cada serviço a cada 5 s (no macOS, o physical footprint, com páginas comprimidas incluídas, como no Activity Monitor) e guarda a última hora (720 medições) por serviço. Dois orçamentos opcionais agem sobre isso, e a vigilância de vazamento não precisa de configuração:

```yaml
services:
  web:
    command: bun run dev:web
    memory_warn: 1.5GB          # soft: over it for two samples in a row → `degraded`, nothing is killed
    max_memory: 4GB             # hard: over it for two samples in a row → on_memory_max
    on_memory_max: restart      # restart (default) | notify
```

| Configuração | O que acontece |
|---|---|
| `memory_warn` | Acima do orçamento por **duas medições seguidas** (~10 s; um pico de build não é um estado), o serviço passa a `degraded` com o motivo `using 2.1 GB, over memory_warn 1.5 GB`. Abaixo dele por duas medições seguidas, volta a `running` sozinho. Precisa ficar abaixo de `max_memory` (`atlas config check` rejeita o contrário). Os tamanhos são lidos como em `max_memory`: `512M`, `1.5GB`, `2048`. |
| `max_memory` + `on_memory_max: restart` (padrão) | Acima do teto por duas medições seguidas, o serviço é reiniciado com um alerta (`using 5.0 GB (max_memory 4.0 GB), restarting (1/3)`); depois de 3 reinícios assim numa execução, ele é parado e marcado como `failed`. |
| `max_memory` + `on_memory_max: notify` | Acima do teto por duas medições seguidas, o Atlas levanta um alerta e deixa o serviço rodando, `degraded` com `using 5.0 GB, over max_memory 4.0 GB` até ele cair abaixo. Para serviços que você prefere reiniciar por conta própria (um banco de dados, um build longo). |

Precedência entre as outras causas de `degraded`: `unhealthy` vence tudo; uma sonda `ready:` com falha vence um erro repetido, que vence o estouro de memória (o achado menos específico: os outros dizem o que está quebrado, este diz que está grande). Enquanto um erro de sonda é o motivo, a memória cair nunca devolve o serviço a `running`; quando a sonda passa e a memória ainda está acima do orçamento, o motivo de memória é o que sobra. Um serviço que não está `running` (starting, failed, stopped) nunca fica degraded por memória.

**Tendência e vazamentos.** Da série, o Atlas deriva um `memory_trend`: `rising`, `flat` ou `falling` (uma inclinação por mínimos quadrados nos últimos 5 minutos, precisa de ~30 s de dados; abaixo de ±2 MB/min é `flat`). Ele também observa o tamanho no fim de todo **reload** (uma linha `[bun] reloaded`, `[vite] hmr update`, `✓ Compiled`, `[nodemon] restarting`, … na saída do serviço; linhas de uma mesma mudança contam uma vez) e de todo **reinício**: um dev server saudável volta a cerca do mesmo tamanho depois de um reload, e um com vazamento cresce a cada vez. Quatro ciclos seguidos sem uma queda de mais de 3% e com pelo menos 64 MB de crescimento no total levantam um alerta, `leak suspected: +600 MB over 12 reloads` (de novo só depois de mais 4 ciclos de crescimento), e o texto acompanha a nota do serviço. Um vazamento suspeito é um aviso, nunca um estado próprio.

Onde aparece: a linha da barra lateral (`memory 2.1 GB · rising +42 MB/min`, `budget warn`, o vazamento), `atlas dev --status` (uma linha `↳` sob um serviço que tenha algo a dizer), o card do Atlas Desktop, e `memory_rss`, `memory_trend`, `memory_trend_mb_min`, `budget_state` e `memory_leak` no arquivo de status e no [`atlas_status`](mcp.md#atlas_status) do MCP; a série inteira é o [`atlas_metrics`](mcp.md#atlas_metrics) do MCP.

### depends_on

Duas formas. A forma de lista espera até cada dependência estar `healthy`:

```yaml
depends_on: [database, redis]
# identical to
depends_on: { database: healthy, redis: healthy }
```

A forma de map escolhe uma condição por dependência:

| Condição | Satisfeita quando |
|---|---|
| `started` | o processo da dependência foi iniciado (para serviços sem comando: a espera pela porta terminou, de um jeito ou de outro) |
| `healthy` (padrão) | a dependência está `running`: a sonda de porta/`health` passou, ou o `ready_log` dela casou |
| `completed_successfully` | o comando da dependência saiu com `0`. O alvo precisa de um `command`; ele é tratado como `oneshot`. |
| `log_ready` | apareceu uma linha que casa com o `ready_log` da dependência. O alvo precisa definir `ready_log`. |

```yaml
services:
  migrate:
    command: bun run db:migrate         # exits 0 when done
    depends_on: { database: healthy }
  api:
    command: bun run dev:api
    port: 3001
    ready_log: 'listening on'
    depends_on: { migrate: completed_successfully }
  web:
    command: bun run dev:web
    depends_on: { api: log_ready }
```

Comportamento:

- Um serviço só é iniciado quando **todas** as condições dele valem. Até lá, a barra lateral mostra `↳ waiting for migrate (completed_successfully)`.
- Se uma condição nunca puder ser cumprida (a dependência falhou, saiu com código diferente de zero ou desistiu de reiniciar), o dependente fica `failed` com o motivo `dependency <name> failed`, e a falha se propaga pela cadeia. Ele nunca espera para sempre.
- Uma dependência que está apenas reiniciando sob a [política de reinício](#política-de-reinício) não é uma falha; os dependentes continuam esperando.
- Um `oneshot` que sai com `0` termina como `stopped` (`done`) e conta como OK no [`atlas dev --ci`](cli.md#atlas-dev).

### Política de reinício

```yaml
services:
  worker:
    command: bun run worker
    restart: on_failure   # no (default) | on_failure | always
    max_restarts: 5       # default 5, 0 = unlimited
```

| `restart` | Reinicia quando o processo filho sai… |
|---|---|
| `no` | nunca |
| `on_failure` | com código diferente de zero ou morto; uma saída limpa com `0` apenas termina (`exited cleanly`) |
| `always` | em qualquer saída |

- Só saídas que o processo filho faz **por conta própria** a disparam. Parar ou reiniciar pela TUI/MCP, sair do Atlas e serviços pausados por um `pause_services` de uma ação nunca são reiniciados automaticamente.
- Backoff antes do reinício *n* (começando em 0): 1 s, 2 s, 4 s, 8 s, 16 s, depois um teto de 30 s.
- O contador zera depois que o serviço fica `running` por 60 s.
- Durante a espera, a barra lateral mostra `↳ restarting in 4s (2/5)`; depois, `↳ restarted ×N`. Quando o orçamento acaba, o serviço fica `failed` com `gave up after N restarts`.
- Evite `restart: always` numa tarefa de execução única: ela é relançada depois de cada sucesso.

### Hostnames

Todo serviço tem um hostname estável formado pelo `name` do projeto, pelo serviço e pelo checkout: `<service>.<project>.localhost`. O serviço `primary` recebe o `<project>.localhost` puro. Em uma worktree git vinculada, o nome do diretório da worktree se junta ao rótulo do projeto, então dois checkouts nunca dividem um nome: `api.shop--coral.localhost`. Os nomes ficam em minúsculas e tudo que não for letra ou dígito ASCII vira `-` (`API_v1` gera `api-v1`); um rótulo com mais de 63 caracteres é encurtado com um hash estável, assim como um nome cujo rótulo outro serviço já tem (`dev:2` ao lado de `dev-2`), então dois serviços nunca dividem um hostname. `ATLAS_URL_PREFIX` substitui o rótulo da worktree e, vazio, o remove.

```yaml
name: shop
primary: web          # web → shop.localhost
services:
  web: { command: bun run dev, port: auto }
  api: { command: bun run api, port: auto }                 # api.shop.localhost
  docs: { command: bun run docs, port: auto, host: guide }  # guide.shop.localhost
```

`atlas config check` falha quando um `host:` pega o hostname de outro serviço ou quando `primary` aponta para um serviço sem `port`. Enquanto o [proxy local](cli.md#atlas-dev-proxy) roda (o `atlas dev` o inicia), esses nomes são as URLs: `http://api.shop.localhost` na tecla de abrir da TUI, no `atlas_status` e no desktop. `proxy: false` mantém o projeto em `http://localhost:<port>`.

### Portas automáticas

`port: auto` tira o número da porta das suas mãos. Na primeira vez que um checkout carrega, o Atlas reserva para ele uma porta entre 20000 e 29999 para aquele serviço, partindo de um hash do caminho do checkout e do nome do serviço e pulando portas que outro checkout já tem ou em que algo está escutando. A reserva fica em `~/.atlas/ports/leases.json`, compartilhado por todos os projetos da máquina, e nunca muda enquanto o checkout existir: um restart, um reload ou o dia seguinte dão a mesma porta, então abas abertas e sockets de HMR continuam funcionando. Duas worktrees do mesmo repositório recebem portas diferentes, por isso o `ATLAS_PORT_OFFSET` não mexe em portas `auto`. Apagar o checkout libera as portas dele na próxima reserva. O Atlas nunca mata um processo para liberar uma porta. Qualquer leitura da configuração faz a reserva, inclusive `atlas config check`, então o número que o check mostra é o que o `atlas dev` vai usar.

A porta chega ao serviço como `PORT` (e em `port_env`, quando definido). Servidores que ignoram `PORT` a recebem como flags quando o comando é uma chamada simples (`vite`, `npx astro dev`, `npm run dev` cujo script é `vite`): Vite, VitePress e React Router recebem `--port N --strictPort --host 127.0.0.1`, Astro, Rsbuild e Angular `--port N --host 127.0.0.1`, Expo e React Native `--port N`, Wrangler `--port N --ip 127.0.0.1`. Um comando composto (`cd web && vite`), ou um que já passa `--port` ou `--host`, fica como está: adicione `--port ${self.port}` você mesmo. Portas fixas nunca são reescritas. O `atlas.local.yaml` pode trocar um serviço para `port: auto` ou de volta para um número.

### Referências entre serviços

Um serviço encontra outro sem nenhum número de porta escrito. No `env:` e no `command:` de um serviço, e no `command:` de uma ação, `${api.url}` vira o endereço da `api` nesta execução:

| Referência | Valor |
|---|---|
| `${api.url}` | o que abrir: o nome pelo [proxy local](cli.md#atlas-dev-proxy) enquanto ele serve o projeto, senão `http://localhost:<port>` |
| `${api.internal_url}` | `http://127.0.0.1:<port>`, para um servidor chamar outro diretamente |
| `${api.port}` | a porta (também uma [automática](#portas-automáticas)) |
| `${api.host}` | o hostname, `api.shop.localhost` |

`${self.port}` se refere ao serviço dono do texto. Elas valem também em `health:` e `open_url:`. Os valores são preenchidos quando o processo inicia, então uma worktree, um reload ou o proxy os mudam sem edição; `${HOME}` e outras variáveis do shell ficam para o shell (uma referência sempre tem ponto). Todo serviço também recebe `ATLAS_URL_<SERVICE>` e `ATLAS_INTERNAL_URL_<SERVICE>` para cada serviço com porta (`api-gateway` gera `ATLAS_URL_API_GATEWAY`), e o próprio como `ATLAS_URL`; um valor definido em `env_files` ou `env:` prevalece. `atlas config check` falha numa referência a um serviço desconhecido (com sugestão), a um campo desconhecido ou a um serviço sem porta. Dois serviços cujos nomes diferem só na pontuação (`api_v1`, `api-v1`) dividiriam a mesma variável, então nenhum a recebe e o check avisa; `${api_v1.url}` ainda alcança cada um.

```yaml
services:
  api: { command: bun run api, port: auto }
  web:
    command: bun run dev --port ${self.port}
    port: auto
    env:
      VITE_API_URL: ${api.url}
```

Um arquivo existente que escreve a porta de outro serviço à mão (`API_URL: http://localhost:3001` enquanto `api` tem `port: 3001`) recebe um aviso do `config check` para cada valor assim: o valor não acompanha `api` quando a porta dele muda (`port: auto`, o offset de uma worktree, que só desloca um valor que é exatamente uma porta). O `atlas config migrate` reescreve cada um como `localhost:${api.port}`: o mesmo texto hoje, e acompanha daí em diante. Ele edita o arquivo no lugar, então comentários e layout ficam, e só mantém uma edição quando o arquivo é relido com aquele único valor mudado e igual depois de preencher a referência; um valor dentro de um mapeamento inline `{ … }` é reportado para você colocar entre aspas. Escolher `${api.url}` (pelo proxy) ou `${api.internal_url}` no lugar é com você: só você sabe se quem lê o valor é um navegador ou um servidor.

### Serviços remotos

Um serviço pesado (um banco de dados, um runtime de IA, um estúdio de vídeo) pode rodar numa máquina mais forte enquanto o resto da stack roda localmente:

```yaml
services:
  db:
    port: 5432                                     # what the local stack connects to
    remote: { ssh: dev-box, port: 5432 }           # where it really listens, seen from dev-box
  ai:
    port: 8000
    remote: { ssh: me@gpu.lan, port: 8000, host: 127.0.0.1 }
    health: http://localhost:8000/health           # probed through the forward
```

- O Atlas não roda nenhuma cópia local. O processo dele é `ssh -N -L <port>:<host>:<remote port> <ssh>` com `BatchMode=yes` (só autenticação por chave: nunca pergunta nada), `ExitOnForwardFailure=yes` (uma porta local ocupada é uma falha, não um no-op silencioso) e keepalives que percebem um link morto em cerca de 45 s.
- No resto, é um serviço comum: estado, a sonda de porta, logs (a saída do ssh é o log do serviço), `depends_on`, profiles, MCP. A porta local do encaminhamento segue o offset de porta por worktree do Atlas Desktop.
- Uma conexão que cai é a forma normal de um encaminhamento terminar, então, sem um `restart:` explícito, ele reinicia com `always` (backoff e `max_restarts` como de costume).
- A sonda de porta só prova que o encaminhamento está de pé; adicione uma URL `health` (ou uma sonda `ready`) para saber se o serviço remoto em si responde.
- `ssh` e `host` precisam ser palavras simples (sem espaços, nunca começando com `-`): elas vão para uma linha de comando do ssh.

## routes

Um backend que o Atlas não inicia ainda ganha um nome: um contêiner do compose (Mailpit, Grafana, o console do MinIO), uma ferramenta que alguém roda à mão (Storybook), um app de desktop com uma porta local.

```yaml
routes:
  mailpit: 8025
  grafana: 3000
```

Cada entrada é endereçável como um serviço com essa porta: `mailpit.shop.localhost` pelo [proxy local](cli.md#atlas-dev-proxy), `${mailpit.url}` no `env:` ou `command:` de um serviço, `ATLAS_URL_MAILPIT` em todo serviço, `atlas dev url mailpit` e a lista `routes` do `atlas_status`. Uma rota não tem estado (o Atlas não a roda): quando nada escuta, o `502` do proxy diz isso. Uma rota não pode ter o nome de um serviço. Um serviço já ganha o nome pela `port`, inclusive os do compose e os `remote:`; `routes:` é para o que não tem bloco de serviço. Para um nome fora de qualquer projeto, use [`atlas dev proxy alias`](cli.md#atlas-dev-proxy).

## profiles

Grupos nomeados de serviços, selecionados com `atlas dev --profile NAME` (repetível; profiles e `SERVICE`s posicionais são unidos):

```yaml
profiles:
  backend: [server, worker]
  front: [web]
```

```text
atlas dev --profile backend                    # server, worker + their depends_on (migrate, database, redis…)
atlas dev --profile backend --profile front    # union
atlas dev --profile front --no-deps            # web only
```

- Os membros precisam ser nomes em `services:`; qualquer outra coisa é um erro de config com uma dica "did you mean" (`profiles.backend[0]: unknown service 'servr' (did you mean 'server'?)`).
- Uma seleção sempre inclui os [`depends_on`](#depends_on) transitivos dos seus membros (infra como `database` só quando algo selecionado precisa dela); `--no-deps` descarta isso. Os serviços deixados de fora aparecem como `off` e podem ser iniciados à mão. Detalhes e códigos de saída: [`atlas dev` › Selecionar serviços](cli.md#selecionar-serviços).
- Sem `--profile` / `SERVICE`, todo serviço inicia: os profiles nunca mudam a execução padrão.
- O `atlas.local.yaml` pode adicionar ou substituir profiles por nome (veja [Overrides locais](#overrides-locais-atlaslocalyaml)).

## infra

```yaml
infra:
  compose_file: packages/infra/dev/compose.yml   # relative to the project root
```

| Campo | Tipo | Descrição |
|---|---|---|
| `compose_file` | string, **obrigatório** | Arquivo compose. O Atlas roda `docker compose -f <file> up -d` (esperando até 15 s pelo daemon do docker, com uma nova tentativa em caso de falha) antes de iniciar os serviços do app. |

Se o compose falha, o Atlas levanta um alerta crítico (`docker`), marca como `failed` os serviços sem comando que têm uma porta e ainda assim inicia os serviços do app. Sair do Atlas **não** roda `docker compose down`; veja [Runtime](runtime.md#encerramento).

## tunnel

```yaml
tunnel:
  enabled: false
  local_port: 54320
  remote_host: localhost
  remote_port: 5432
  ssh_host: prod-db          # entry in ~/.ssh/config
  keepalive_interval: 15
  keepalive_max: 3
  reconnect_cooldown: 30
```

| Campo | Tipo | Padrão | Descrição |
|---|---|---|---|
| `enabled` | bool | `true` | `false` mantém o bloco, mas desliga o túnel. |
| `local_port` | integer | **obrigatório** | Porta local encaminhada. |
| `remote_host` | string | **obrigatório** | Host do lado remoto. |
| `remote_port` | integer | **obrigatório** | Porta do lado remoto. |
| `ssh_host` | string | **obrigatório** | Alias do host SSH. |
| `keepalive_interval` | integer | `15` | `ServerAliveInterval` (segundos). |
| `keepalive_max` | integer | `3` | `ServerAliveCountMax`. |
| `reconnect_cooldown` | integer | `30` | Segundos entre tentativas de reconexão. |

Quando o bloco existe e `enabled` não é `false`, o Atlas abre o túnel **no boot, em segundo plano** (a interface nunca espera por ele):

```
ssh -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=<keepalive_interval> \
    -o ServerAliveCountMax=<keepalive_max> -o BatchMode=yes \
    -L <local_port>:<remote_host>:<remote_port> <ssh_host>
```

- `BatchMode=yes`: o ssh nunca pergunta nada, então uma chave ausente ou um host key desconhecido falha rápido em vez de corromper a TUI. Antes de habilitar, confirme que `ssh <ssh_host>` funciona sem interação (agente carregado, host key aceito).
- O túnel está **pronto** quando `local_port` aceita uma conexão TCP (até 15 s).
- O ssh roda na própria sessão (`setsid`, stdin `/dev/null`); o stderr dele vai para a aba de log `tunnel` e para `.logs/tunnel.log`.
- A saúde é verificada a cada segundo. Se o ssh morre ou a porta local para de responder, o Atlas reconecta com backoff exponencial: 5 s, 10 s, 20 s, … até o teto de `reconnect_cooldown` segundos. Uma troca do gateway padrão (mudar de Wi-Fi/VPN, no macOS) reconecta na hora.
- Se o túnel não consegue subir, o Atlas levanta um **alerta crítico** chamado `tunnel`, cuja mensagem termina com a última linha de stderr do ssh (uma vez por episódio de falha, não a cada nova tentativa).
- Se algo já aceita conexões em `local_port` e o Atlas não o iniciou, o Atlas o usa como está e nunca o encerra. O Atlas nunca encerra por porta.
- O estado aparece no bloco **TÚNEL** da barra lateral, em `atlas dev --status`, em `.logs/.tui-status.json` e no `atlas_status` do MCP (`tunnel: {state, local_port, ssh_host}`, `null` quando nenhum túnel está rodando). Veja [Runtime](runtime.md#túnel-ssh).

Com `enabled: false`, o bloco continua configurado, mas nada inicia no boot; uma ação com [`open_tunnel: true`](#actions) o inicia sob demanda.

Na saída, o túnel é fechado (SIGTERM ao ssh que o Atlas iniciou), a menos que você tenha desligado **Encerrar o túnel ao sair** com `t` na TUI; nesse caso ele continua rodando e fica registrado em `.logs/.tunnel.pid` para a próxima partida reaproveitá-lo. `--headless` e `--ci` sempre o fecham.

## actions

Comandos personalizados ligados a uma tecla, mostrados na ajuda (`?`) e na paleta de comandos (`:`).

```yaml
actions:
  - key: c
    label: Run check
    command: bun run check

  - key: u
    label: DB refresh local
    command: bun run db:refresh-local
    pause_services: [server, worker]

  - key: R
    label: Reset local DB
    command: bun run db:reset
    confirm: "This wipes the local database. Continue?"
```

| Campo | Tipo | Padrão | Descrição |
|---|---|---|---|
| `key` | um caractere | **obrigatório** | Diferencia maiúsculas de minúsculas. Não pode ser uma [tecla embutida](tui.md#atalhos-de-teclado), o `open_key` de um serviço nem ser usada por outra ação. |
| `label` | string | **obrigatório** | Nome na ajuda, na paleta, na barra lateral e nos toasts, e o que o [MCP](mcp.md) usa para casar (sem diferenciar maiúsculas). |
| `command` | string | **obrigatório** | Executado com `sh -c` na raiz do projeto, com os `env_files` aplicados. |
| `confirm` | string | nenhum | Mostra um modal de confirmação (título = `label`, corpo = este texto) antes de executar, qualquer que seja o gatilho. `Enter`/`y` executa, `Esc`/`n` cancela. Com `pause_services`, o modal acrescenta uma linha `Pauses: web, api`. Pelo MCP, a ação é recusada até a chamada passar `confirmed: true`. |
| `pause_services` | lista de strings | `[]` | Serviços parados (estado `suspended`) antes de o comando rodar e reiniciados quando ele termina. Só os serviços que estão `running` ou `starting` quando a ação começa são pausados, e só esses são reiniciados; um que você tinha parado continua parado. |
| `session` | bool | `false` | Abre uma aba interativa dedicada que transmite stdout/stderr, com stdin anexado. Veja [sessions](tui.md#sessões-e-anexar). |
| `input_map` | map string→string | `{}` | Só em session: quando anexado, apertar uma tecla envia ao stdin a string mapeada em vez da própria tecla. |
| `platform` | `ios` \| `android` | nenhum | Só em session: mostra primeiro um seletor de dispositivo e injeta as [configurações mobile](#mobile). |
| `device_id` | string | nenhum | Fixa o nome de um simulador ou um serial do adb; pula o seletor. Por exemplo `"iPhone 16 Pro"`, `"emulator-5554"`. |
| `host_mode` | `auto` \| `lan` \| `simulator` | `auto` | Ações session com `platform`: qual host o dev server anuncia ao dispositivo. O Atlas define `TAURI_DEV_HOST` e `ATLAS_DEV_HOST` no ambiente da sessão (uma variável que você já definiu por `env_files`, pelo `env:` de um serviço ou pelo seu shell é mantida). `simulator` → `127.0.0.1`. `lan` → o IPv4 de LAN da interface da rota padrão (recorre a `127.0.0.1` se não for possível determiná-lo). `auto` → `lan` quando o dispositivo selecionado é físico (iOS: um dispositivo do `devicectl`; Android: qualquer serial que não comece com `emulator-`), senão `simulator`. Veja [host_mode](#host_mode). |
| `heavy` | bool | `false` | Roda o comando pela [fila de jobs pesados](cli.md#atlas-work-run---heavy) da máquina inteira (`atlas work run --heavy --label <label> -- <command>`): no máximo N jobs pesados rodam ao mesmo tempo na máquina toda, qualquer que seja o projeto, a worktree ou o agente que os iniciou (padrão `min(cores / 2, GB of memory / 8)`), e os demais esperam em ordem, com a operação da barra lateral mostrando a espera. Use para ações que fazem build, rodam suítes de testes ou benchmarks. Também funciona em ações session. Precisa de um atlas que tenha a fila (versões mais antigas rejeitam esta chave: um repositório que precisa funcionar com qualquer atlas instalado chama um script wrapper, como o `scripts/heavy.ts` deste repositório). |
| `cache` | map | nenhum | Guarda em cache o resultado da ação para a máquina inteira ([`atlas work run --cache`](cli.md#cache-de-tarefas-atlas-run---cache-atlas-cache)): uma execução idêntica (mesmo comando, mesmos bytes em `inputs`, mesmos valores de `env` e versões de `tools`) restaura `outputs`, reproduz o log e não roda nada; só uma execução bem-sucedida é armazenada. Chaves: `inputs` (globs relativos à raiz do projeto, `.gitignore` respeitado, edições não commitadas contam; omitido = todo arquivo que o git não ignoraria), `outputs` (arquivos ou pastas dentro do projeto, restaurados num acerto), `env` (nomes de variáveis cujos valores entram na chave), `tools` (programas cujo `--version` entra na chave). Combina com `heavy`. Chaves desconhecidas são erros de config. |
| `group` | string | nenhum | Rótulo que agrupa ações: a tela de ajuda (`?`) lista primeiro as ações sem grupo, depois cada grupo na ordem da primeira aparição, sob um cabeçalho; a paleta de comandos (`:`) prefixa as ações agrupadas com `Group ›` (e também casa o nome do grupo na busca). Uma string vazia conta como sem grupo. |
| `open_tunnel` | bool | `false` | Antes de o comando rodar, garante que o [`tunnel`](#tunnel) está de pé: ele é iniciado sob demanda mesmo com `tunnel.enabled: false`, esperando até 15 s (a operação da barra lateral mostra `opening tunnel…`). Se ele não conseguir subir, a ação **falha com o motivo e o comando não roda**. Um túnel que a ação precisou abrir sob demanda é **fechado quando a ação termina**, com sucesso ou falha (se várias ações `open_tunnel` se sobrepõem, a última o fecha; um túnel que já estava de pé, por exemplo com `enabled: true`, é deixado em paz). Exige um bloco `tunnel:`, senão a config é rejeitada (`actions[N].open_tunnel`). |

Comportamento de uma ação que não é session:

- Enquanto roda, a barra lateral mostra um bloco **OPERAÇÕES**: spinner, rótulo, tempo decorrido `mm:ss`, última linha de saída. O sucesso o limpa; a falha mantém `✗` e a última linha até a próxima execução ou por 30 s.
- Disparar a mesma ação enquanto ela ainda roda é ignorado (`<label> já está em execução`).
- Quando termina, os serviços pausados são reiniciados (com sucesso ou falha).
- `atlas dev --headless` pode rodar ações pelo MCP, mas não ações com `platform` (elas precisam do seletor de dispositivo da TUI).

### host_mode

Para ações session com `platform`, o Atlas decide qual endereço de host o dev server deve anunciar e o exporta como `TAURI_DEV_HOST` e `ATLAS_DEV_HOST` (use a que a sua ferramenta ler, por exemplo `vite --host $ATLAS_DEV_HOST`):

| `host_mode` | Valor |
|---|---|
| `simulator` | `127.0.0.1` |
| `lan` | IPv4 de LAN da interface da rota padrão. macOS: `route -n get default` → interface → `ipconfig getifaddr <if>`. Linux: o `src` de `ip route get 1.1.1.1`. Recorre a `127.0.0.1` se não for possível determiná-lo. |
| `auto` (padrão) | `lan` quando o dispositivo selecionado é físico, senão `simulator`. iOS: um dispositivo listado pelo `xcrun devicectl` é físico, um simulador `simctl` não é. Android: um serial que começa com `emulator-` é um emulador, qualquer outro é hardware. Um dispositivo que o Atlas não consegue classificar (ou nenhum selecionado) é tratado como simulador. |

A consulta roda fora do runtime assíncrono. Uma variável que você já definiu (`env_files`, o `env:` de um serviço ou o ambiente de onde o Atlas foi iniciado) nunca é sobrescrita; a outra ainda é definida.

## mobile

Configurações das ações com `platform:`. Elas ficam perto de segredos, então mantenha-as no `atlas.local.yaml`.

```yaml
mobile:
  ios:
    team_id: A6FCTW4KP6        # exported to the action as APPLE_DEVELOPMENT_TEAM
    bundle_id: com.example.app # optional override
  android:
    keystore: ~/.android/debug.keystore
```

| Campo | Tipo | Descrição |
|---|---|---|
| `mobile.ios.team_id` | string | Team ID do Apple Developer. Exportado como `APPLE_DEVELOPMENT_TEAM` para as ações session de iOS. |
| `mobile.ios.bundle_id` | string | Override do bundle identifier. |
| `mobile.android.keystore` | string | Caminho do keystore para assinatura. |

Hoje o Atlas lê só o `team_id` (para definir `APPLE_DEVELOPMENT_TEAM`); os outros campos são validados e mantidos na config.

## env_files

```yaml
env_files:
  - .env
```

Arquivos no estilo dotenv (caminhos relativos à raiz do projeto), carregados em ordem (o último vence) e injetados em todo serviço e em toda ação/sessão. Arquivos ausentes são ignorados em silêncio. Sintaxe aceita: `KEY=VALUE`, `export KEY=VALUE`, aspas simples ou duplas, comentários com `#` (de linha inteira, ou no fim depois de um espaço em valores sem aspas), linhas em branco, `=` dentro de valores.

`env_files` só vale no `atlas.yaml`; o `atlas.local.yaml` não pode defini-lo.

O Atlas **não** limpa o ambiente que herda (não há allowlist): toda variável do shell que iniciou o Atlas chega aos serviços e às ações. Os `env_files` têm precedência **maior** que o ambiente herdado, então uma chave definida nos dois vem do arquivo. Variáveis que você quer forçar a ficar desligadas (por exemplo `MASTRA_SKIP_DOTENV`) precisam ser definidas explicitamente no `env:` de um serviço.

## worktree

```yaml
worktree:
  shared: [.env, node_modules]   # dirs symlinked, files copied from the main checkout
  seed: [node_modules, target]   # heavy dirs cloned copy-on-write before setup (omit = detect, [] = off)
  setup: 'bun install && {{action: Build web}} && bun run db:migrate'
  package_store: true            # bun/pnpm install from one machine-wide store (default; false = off)
  archive: docker compose -p "$ATLAS_WORKSPACE_NAME" down
  setup_timeout: 600             # seconds (default 600)
```

Usado pelo Atlas Desktop quando ele cria ou exclui uma worktree git deste repositório. O `setup` roda com `sh -c` na worktree nova, numa aba de terminal chamada "Setup"; o `archive` roda antes da exclusão. Os dois recebem `ATLAS_ROOT_PATH` (checkout principal), `ATLAS_WORKTREE_PATH`, `ATLAS_WORKSPACE_NAME` e `ATLAS_PORT_OFFSET`.

### Seed de diretórios

Uma worktree nova começa sem `node_modules` e sem `target/`, então o `setup` reinstala e recompila tudo (um `target/` frio tem de 2 a 4 GB e cerca de 100.000 arquivos). Com `seed`, o Atlas clona esses diretórios do checkout principal **antes de o `setup` rodar**, então `bun install` e `cargo build` só fazem a diferença.

- **O que recebe seed.** Omitido: detectado a partir da raiz do repositório, `node_modules` com um `package.json`, `target` com um `Cargo.toml`. Uma lista nomeia exatamente esses diretórios (caminhos relativos, sem `..`); `seed: []` desliga. Um diretório que o checkout principal não tem, ou que a worktree nova já tem (o git o extraiu, ou o `shared` o ligou), é deixado em paz. O `shared` vence o `seed` para o mesmo caminho.
- **Sem seed: virtualenvs do Python.** Um virtualenv não é relocável: os shebangs de `bin/*` e o `pyvenv.cfg` guardam o caminho absoluto do checkout principal, então um clone continuaria rodando o interpretador e o `site-packages` do checkout principal (as instalações editáveis da worktree ficariam sem uso, em silêncio). Qualquer diretório listado com um `pyvenv.cfg` (`.venv`, `venv`, um nome personalizado) é recusado com uma nota visível, e `.venv` nunca é detectado automaticamente. Recrie-o no `setup` (`uv sync`, `python -m venv .venv && pip install -e .`).
- **`node_modules`.** As entradas de `node_modules/.bin` são symlinks relativos e sobrevivem ao clone. Algumas ferramentas guardam caminhos absolutos em caches dentro dele (por exemplo `node_modules/.cache`, `.vite`, `.astro`, caches do Babel/webpack/ESLint indexados por caminho) e addons nativos compilados no lugar podem embutir o caminho de origem: isso é recompilado ou invalidado na primeira execução na worktree, no pior caso custando a partida a frio daquela ferramenta; tire `node_modules` do `seed` se algo se comportar mal.
- **Como.** Um clone copy-on-write: `clonefile(2)` no macOS (APFS), `FICLONE` por arquivo no Linux (btrfs, XFS com reflink, bcachefs). Os blocos são compartilhados até um dos lados escrever, então leva milissegundos e nenhum disco, e escrever na worktree nunca muda o checkout principal (o Atlas nunca faz hardlink de uma árvore: uma escrita chegaria à origem). No macOS, o `target` e o `node_modules` com seed recebem um arquivo `.metadata_never_index`, para o Spotlight não indexá-los.
- **Quando não dá para clonar** (outro volume, ext4, tmpfs, Windows: o clone de blocos no ReFS não é tentado), o diretório é **pulado, nunca copiado por inteiro**, e a linha de progresso e o toast de pronto avisam isso. Checkouts remotos (SSH) não recebem seed.
- **Cargo.** Um clone puro de `target/` **não** é seguro: o Cargo dá o mesmo nome a uma unidade de build nos dois checkouts e depois confia na data de modificação ([cargo#12516](https://github.com/rust-lang/cargo/issues/12516)), então um build feito no checkout principal depois de a worktree ser criada parece atualizado nela, e a worktree roda o código do checkout principal, sem aviso. Por isso o Atlas remove do clone, antes de ele aparecer na worktree, as unidades de build e os binários finais de todo pacote local (membros do workspace e dependências por caminho, segundo o `cargo metadata --offline` e o `Cargo.lock`; o lock da worktree nunca é alterado, e um lock desatualizado significa não clonar) e o `incremental/`. As dependências do registry e do git, a parte cara, são reaproveitadas. O primeiro build compila só o seu código. Os arquivos que você guarda em `target/` ficam. Quando o Atlas não reconhece o layout do `target/`, ou o `cargo metadata` falha, ele não clona o `target/` e diz o motivo. O clone é dono dos próprios blocos, então excluir o checkout principal depois não quebra nada. Nunca compartilhe um `CARGO_TARGET_DIR` ou `build.build-dir` entre worktrees: o risco de binário errado é o mesmo.
- **Tempo.** A etapa de progresso `seed` traz `clonou … em N ms`; quando o terminal Setup termina, um toast acrescenta `setup N s`. Os mesmos números estão no payload `done` de `worktree://progress` (`seed: {seeded, skipped, ms}`).

### Etapas em cache no `setup`

Um `{{action: <label or key>}}` no `setup` é substituído pelo comando daquela ação em `actions:`. Quando a ação tem um [bloco `cache:`](#actions), a etapa roda por `atlas work run --cache`: uma worktree nova cujos arquivos de entrada têm os mesmos bytes de uma que já compilou **restaura as saídas do cache de tarefas e não roda nada**. A chave do cache ignora o diretório, então o build do checkout principal serve a todas as worktrees até as fontes diferirem.

```yaml
actions:
  - key: b
    label: Build web
    command: bun run build
    cache: { inputs: ['src/**', bun.lock], outputs: [dist] }
worktree:
  setup: 'bun install && {{action: Build web}}'   # quote it: `: ` starts a mapping in a plain YAML scalar
```

Uma ação sem `cache:` é inserida como o próprio comando simples (ainda atrás da fila de jobs pesados quando `heavy: true`). Uma referência que não nomeia nenhum label ou key de ação é um erro de config (`atlas config check`), então um erro de digitação nunca deixa uma worktree pela metade.

### Package store (`package_store`)

Enquanto o `setup` roda, um projeto bun ou pnpm instala a partir de um store único da máquina em `~/.atlas/pkgstore` (`ATLAS_PKGSTORE_DIR` o move): `BUN_INSTALL_CACHE_DIR` para o bun, `npm_config_store_dir` (o `store-dir` do pnpm) para o pnpm. Um pacote é baixado e descompactado uma vez; o `node_modules` de cada worktree é clonado ou ligado por hardlink a partir dele pelo gerenciador de pacotes. O gerenciador é detectado por `bun.lock`/`bun.lockb` ou `pnpm-lock.yaml`; npm e yarn ficam de fora, e uma variável de store que já esteja no seu ambiente vence. `package_store: false` desliga. Só checkouts locais.

**Vite e "outside of Vite serving allow list".** O `package_store` não causa isso. Com o layout padrão do bun e com o pnpm, todo `node_modules/<dep>` fica dentro do checkout (clonado ou com hardlink a partir do store). Os symlinks que saem do projeto vêm do `install.globalStore = true` do bun (no `~/.bunfig.toml` ou no `bunfig.toml` do projeto): `node_modules/.bun/<dep>` aponta então para `<cache>/links/`, que normalmente é `~/.bun/install/cache` e vira `~/.atlas/pkgstore/links` enquanto o `package_store` define `BUN_INSTALL_CACHE_DIR`. O Vite resolve esses links para o caminho real e recusa arquivos fora da raiz do workspace. Libere o store na configuração do Vite do projeto (o Astro aceita o mesmo bloco `vite`):

```ts
// vite.config.ts (astro.config.mjs: vite: { server: { fs: { allow: [...] } } })
import { homedir } from "node:os";
import { join } from "node:path";

export default {
  server: {
    fs: {
      // o próprio projeto, mais o store de pacotes para o qual `node_modules` aponta
      allow: [".", join(homedir(), ".atlas", "pkgstore"), join(homedir(), ".bun", "install", "cache")],
    },
  },
};
```

Ou desligue o `globalStore` no projeto (`[install]` `globalStore = false` no `bunfig.toml` dele), ou use `package_store: false`, para que o `node_modules` fique autocontido.

### Qual a velocidade de uma worktree nova

`cargo test -p atlas-cli --test worktree_fast_start -- --nocapture` cria worktrees reais com `git worktree add` de um repositório de fixture (um `node_modules` de 1.500 arquivos, um build de 1,5 s como substituto numa ação em cache) e imprime o tempo até ficar pronta. Medido num Mac Apple M-series, APFS: **a frio 1,68 s** (instalação e build rodam), **a quente 47 ms** (`node_modules` clonado em 13 ms, build restaurado do cache em 8 ms). Os substitutos são custos fixos, então isso prova o mecanismo, não os tempos do próprio bun ou cargo: num projeto real, o caminho a quente é a passada incremental do gerenciador de pacotes mais o que não está em cache. O limite de aceitação da issue (um fluxo parecido com issue:start abaixo de 30 s) é verificado por esse teste, que também roda onde o sistema de arquivos não consegue clonar (o seed é então pulado e só conta a economia do cache).

### Offset de porta

Cada worktree criada pelo Atlas recebe um offset de porta (100, 200, …), guardado em `~/.atlas/desktop/projects.json`; qualquer comando `atlas` naquele checkout o aplica, e `ATLAS_PORT_OFFSET` tem prioridade. Com um offset `N`, o atlas soma `N` à `port` de todo serviço, a `tunnel.local_port`, a todo valor de `env` de serviço igual à porta de algum serviço e ao `:<port>` em `open_url`/`health`. Serviços com `port: auto` mantêm a própria reserva e não são deslocados. Experimente: `ATLAS_PORT_OFFSET=100 atlas config check`. O título da TUI mostra `ports +N`. Duas worktrees sem offset compartilham uma porta fixa e o segundo servidor não consegue usá-la; um servidor crew dá a cada tarefa cujo perfil lista serviços um offset próprio ([O ambiente de desenvolvimento de um crewmate e a revisão da tarefa](crew.md#o-ambiente-de-desenvolvimento-de-um-crewmate-e-a-revisão-da-tarefa)).

## affected

A resposta do próprio projeto para "o que esta mudança afeta?", lida pela ferramenta MCP [`atlas_affected`](mcp.md#atlas_affected) para um agente rodar os testes, rotas e builds que uma mudança pode quebrar, em vez da suíte inteira. Três formas, todas opcionais ([`checks`](#checks) também é o que o [`atlas work check`](cli.md#atlas-work-check) executa); sem o bloco, o `atlas_affected` recorre às ações cujos [`cache.inputs`](#actions) casam com os arquivos alterados.

```yaml
affected:
  command: bun scripts/affected.ts --json   # a plugin: changed files on stdin, JSON on stdout
  rules:                                    # or declare the graph inline
    - match: ['crates/atlas-core/**']
      tasks: [Run checks]                   # action labels
      tests: ['cargo test -p atlas-core']
      routes: [/docs]
      builds: [site]
```

| Chave | Tipo | Descrição |
|---|---|---|
| `command` | string | Executado com `sh -c` na raiz do projeto (`cmd /c` no Windows). Recebe os arquivos alterados no stdin, um por linha, relativos à raiz do projeto, e imprime no stdout o JSON `{"tasks": [], "tests": [], "routes": [], "builds": []}` (toda chave é opcional, cada uma uma lista de strings; outras chaves são ignoradas). Um código de saída diferente de zero ou uma saída que não seja esse JSON é um erro devolvido ao agente, nunca um fallback silencioso. Vence `rules`. |
| `rules` | lista | `match` (globs relativos à raiz do projeto, `**` atravessa pastas; pelo menos um) e qualquer um entre `tasks` (precisa ser o `label` de uma ação, sem diferenciar maiúsculas), `tests`, `routes`, `builds`. Uma regra se aplica quando qualquer arquivo alterado casa com qualquer um dos globs dela; a resposta é a união das regras que casam, sem duplicatas, na ordem dos arquivos. |

#### checks

As verificações do projeto, declaradas uma vez só. O [`atlas work check`](cli.md#atlas-work-check) executa as que a mudança alcança, e o `atlas_affected` responde a partir delas quando não há `command` nem `rules` (`tasks` são os ids e `tests` os comandos).

```yaml
affected:
  checks:
    - id: web
      run: bun test apps/web
      match: ['apps/web/**', 'package.json', 'bun.lock']
      needs: [node_modules]
      setup: bun install
    - id: api
      run: cargo nextest run -p api
      match: ['crates/api/**', 'Cargo.toml', 'Cargo.lock']
      heavy: true
      budget: 120
  ignore: ['**/*.md', 'LICENSE']
```

| Chave | Tipo | Descrição |
|---|---|---|
| `id` | string | Nome único: letras, números, `.`, `_`, `-`. |
| `run` | string | Comando de shell, executado na raiz do projeto. Saída 0 é aprovação. |
| `match` | lista | Globs relativos à raiz do projeto; um arquivo alterado que case com um deles alcança a verificação. Pelo menos um. |
| `heavy` | bool | Espera a vez na fila da máquina do [`atlas work run --heavy`](cli.md#atlas-work-run---heavy). |
| `volatile` | bool | Lê a rede ou o relógio: nunca é pulada por já ter passado. |
| `budget` | segundos | Acima dele (sem contar a espera na fila) a verificação continua aprovada, e a execução avisa com `check.over_budget` e o tempo; na saída do nextest e do bun, os cinco testes mais lentos são nomeados. |
| `writes` | bool | Altera arquivos da árvore enquanto roda: começa quando todas as outras terminam, e nunca junto de outra. |
| `needs` | lista | Caminhos que precisam existir. Se faltar um, o resultado é `check.cannot_run`, não uma falha. O mesmo vale para um comando não encontrado (saída 127). |
| `setup` | string | O comando que deixa esta máquina pronta para a verificação, mostrado junto de `check.cannot_run`. |

`affected.ignore` é uma lista de globs que nenhuma verificação lê. Um caminho alterado que nenhuma verificação casa e que o `ignore` não cita executa **todas**, assim como uma mudança fora da pasta do projeto. O `atlas work check` lê este bloco só do `atlas.yaml`: o `atlas.local.yaml` não muda o que uma prova cobre.

Um projeto cuja lista é calculada não declara `checks`: o `command` dele as imprime, como `"checks": [{"id", "run", "why", "heavy", "volatile", "writes", "needs", "setup", "budget"}]` (`id` e `run` obrigatórios) ao lado das outras chaves. O `atlas work check` executa essa lista, já escolhida para os arquivos do stdin, e acrescenta o argumento `--all` ao comando quando tudo precisa rodar. O que ele imprime segue as mesmas regras acima (`check.bad_config`), e declarar os dois é recusado. Uma resposta sem `checks` não muda nada.

Chaves desconhecidas são erros de config; também são uma regra sem `match`, um glob que não é interpretado, um `command` em branco e uma entrada de `tasks` que não nomeia nenhuma ação. `affected` só vale no `atlas.yaml`. Este repositório declara `affected: { command: bun scripts/check-changed.ts --json --stdin }`: o plano que `bun run check:changed` executaria para os arquivos do stdin, como JSON, sem executá-lo.

## land

Como o [`atlas work land`](cli.md#atlas-work-land) termina uma mudança comprovada. É lido do `atlas.yaml` do branch base, então uma mudança não decide como ela mesma é integrada.

```yaml
land:
  how: merge
  merge: gh pr merge {pr} --squash --match-head-commit {head}
  generated:
    'i18n/**/lock.json': bun run i18n:fix
```

| Chave | Tipo | Descrição |
|---|---|---|
| `how` | `ready` (padrão), `push`, `merge` | `ready` envia o branch comprovado e deixa para uma pessoa. `push` é para repositórios sem pull request: faz fast-forward da base, nunca com force. `merge` executa `merge`. |
| `merge` | string | Comando do `how: merge`, com `{pr}`, `{branch}` e `{head}` (o padrão está acima). A recusa dele é a da integração, com as palavras dele. |
| `generated` | mapa | Glob de arquivos gerados para o comando que os escreve. Um conflito de merge num arquivo desses não é tarefa de uma pessoa. Os comandos rodam depois do merge da base; para um arquivo em conflito o comando roda uma vez por arquivo, com o caminho em `ATLAS_LAND_FILE` e os marcadores de conflito no lugar, e pode reescrever o arquivo inteiro ou só as linhas em conflito. Um marcador que sobrar é um conflito como qualquer outro. `ATLAS_LAND_FILE` não é definida quando não há conflito nos arquivos do comando. |

A worktree da integração é preparada como uma nova: o seed e o `setup` de [`worktree`](#worktree) rodam antes das verificações.

## agents

O que um agente de IA pode fazer pelas [ferramentas de controle do MCP](mcp.md#permissões-do-agente-e-auditoria) (`atlas_restart_service`, `atlas_stop_service`, `atlas_start_service`, `atlas_run_action`, `atlas_up`, `atlas_reload`, `atlas_share`). Sem um bloco `agents:`, nada é restrito, exceto o `atlas_share`. A chave de uma linha para deixar só com leitura:

```yaml
agents:
  control: deny
```

| Chave | Valor | Significado |
|---|---|---|
| `control` | `allow` \| `deny` | Padrão para toda ferramenta de controle sem entrada própria. |
| `restart_service`, `stop_service`, `start_service` | `allow`, `deny`, `{ allow: [services] }` ou `{ deny: [services] }` | Por ferramenta. Uma lista nomeia serviços: `allow` admite só esses, `deny` recusa só esses. |
| `run_action` | igual | As listas nomeiam ações por key ou label (sem diferenciar maiúsculas), o que o agente usou. |
| `up`, `reload` | `allow` \| `deny` | `atlas_up` (inicia a stack em segundo plano) e `atlas_reload` (relê o `atlas.yaml`). Ferramentas da stack inteira: sem listas. Permitidas, a menos que `control: deny` ou esta entrada diga o contrário. |
| `chat` | `allow` \| `deny` | `atlas_chat_send`, `atlas_chat_queue` (ao alterar) e `atlas_chat_stop`: conduzir os [chats de projeto](cli.md#atlas-chat). Permitidas, a menos que `control: deny` ou esta entrada diga o contrário. Nenhuma entrada deixa um agente responder a um pedido de permissão. |
| `share` | `allow`, `deny`, `{ allow: [services] }` ou `{ deny: [services] }` | `atlas_share`: uma URL pública para um serviço. **Negado a menos que esta entrada permita**, diga o `control:` o que disser, porque a URL coloca o serviço na internet. Fechar um compartilhamento é sempre permitido. |

`stop_gate: false` desliga a [trava de parada](agents.md#a-trava-de-parada), que fica ligada em um projeto que declara verificações. Um `atlas` anterior à trava recusa a chave.

`guard` não é sobre o MCP: define o que a [proteção para agentes](contributing.md#proteções-para-agentes) (`atlas hook`) recusa nos comandos e edições do próprio agente. `default` recusa o que faria alguém perder trabalho; `strict` também recusa escritas fora da worktree do próprio agente, push para branches protegidas e merges. Sem a chave o nível é `default`, exceto em um repositório que confia em uma proteção própria ([detalhes](contributing.md#proteções-para-agentes)). Um `atlas` anterior à proteção nativa recusa a chave.

```yaml
agents:
  guard: strict
```

Precedência: a entrada própria da ferramenta, depois `control`, depois allow. Um `allow: []` vazio recusa tudo naquela ferramenta; um `deny: []` vazio não recusa nada.

```yaml
agents:
  control: deny
  restart_service: { allow: [worker, web] }   # may restart these two, nothing else
  run_action: { deny: [Reset local DB] }      # overrides control: deny for run_action: all actions except this one
```

As ferramentas de leitura (status, logs, config, esperar ficar pronto) nunca são restritas, e você também não: a TUI, o Atlas Desktop e a CLI ignoram a política. O atlas dev a aplica no socket de controle, então todo cliente MCP é coberto; uma chamada recusada devolve `this project's atlas.yaml denies agents restart_service on api: ask the developer to run it, …`. Toda chamada, permitida ou não, é registrada em `.logs/atlas-audit.log`.

`agents:` só vale no `atlas.yaml`; o `atlas.local.yaml` não pode defini-lo nem afrouxá-lo (ele é reportado como campo desconhecido). A política é lida quando o `atlas dev` inicia; o `atlas_reload` aplica o resto do arquivo, mas nunca um bloco `agents:` alterado (ele informa `needs_restart: ["agents"]`). Uma chave com erro de grafia (`restart_servce`) é um erro de config, nunca um projeto aberto em silêncio; o `atlas config check` a reporta.

## Overrides locais (`atlas.local.yaml`)

O `atlas.local.yaml` é mesclado sobre o `atlas.yaml` no momento do carregamento. Faça commit do `atlas.yaml`; coloque o `atlas.local.yaml` no gitignore.

```yaml
name: myapp-local
pre_command: ""                  # skip dependency install on this machine

services:
  web:
    port: 3002
  redis:
    enabled: false

tunnel:
  ssh_host: my-personal-alias

actions:
  - key: S                       # replaces the action with key S, or adds it
    label: Seed (local fixtures)
    command: cd apps/api && bun run db:seed:local

mobile:
  ios:
    team_id: A6FCTW4KP6
```

O que pode ser sobrescrito:

| Chave | Regra de mesclagem |
|---|---|
| `name` | substitui |
| `pre_command` | não vazio substitui; `""` desativa; omitido mantém o base |
| `pre_command_when` | substitui |
| `services.<name>` | qualquer campo do serviço, com os mesmos tipos e checagens do `atlas.yaml` (um erro de digitação continua sendo chave desconhecida): cada chave substitui a do projeto, exceto `env:`, que é mesclado por variável, então uma máquina adiciona `DEBUG: "1"` sem repetir as compartilhadas. Entradas de serviços que não estão no `atlas.yaml` são ignoradas. |
| `tunnel` | campo a campo; ignorado se o `atlas.yaml` não tem `tunnel` |
| `infra` | substitui o bloco inteiro |
| `profiles` | mesclado por nome: o mesmo nome substitui a lista daquele profile, um nome novo é adicionado. Os membros são validados contra os `services` mesclados |
| `actions` | mesclado por `key`: a mesma key substitui a ação, uma key nova é acrescentada |
| `mobile.ios`, `mobile.android` | cada um substitui a seção base |

Só no `atlas.yaml`: `primary`, `proxy`, `routes`, `worktree`, `land`, `affected`, `agents`, `deploy`, `env_files`. No `atlas.local.yaml` são reportados como campos desconhecidos.

## Validação

O Atlas valida os dois arquivos antes de fazer qualquer coisa (`atlas dev`, `--headless`, `--ci` e a ferramenta de config do `atlas mcp` falham todos com as mesmas mensagens):

```text
$ atlas config check
3 config errors:
  atlas.yaml: services.web.helth: unknown field (did you mean 'health'?)
  atlas.yaml: services.web.depends_on.dbb: unknown service 'dbb' (did you mean 'db'?)
  atlas.yaml: services: dependency cycle: api -> web -> api
```

`atlas config check [--dir <path>]` imprime `OK: <path>/atlas.yaml is valid` e sai com `0`, ou imprime todos os erros e sai com `1`. Verificações:

- campo desconhecido em qualquer profundidade, com uma sugestão por distância de edição
- tipos errados ou campos obrigatórios ausentes (reportados como um único erro de parse)
- os alvos de `depends_on` existem, sem autodependência e sem ciclos
- `log_ready` exige `ready_log` no alvo; `completed_successfully` exige um `command` no alvo
- `ready_log` é uma regex válida
- `ready` define exatamente um entre `http` e `command`
- serviços habilitados têm `port`s únicas (serviços desabilitados não ocupam porta)
- todo membro de `profiles` é um serviço conhecido
- as referências (`${api.url}`) citam um serviço que existe e tem porta
- um `host:` ou uma rota não pega o nome de outro serviço, e o `primary` tem `port`
- `autostart: on_request` tem `port`, e `idle_stop` anda junto com ele
- `remote:` tem `port` e não tem `command`
- `open_tunnel` tem um `tunnel:`
- as `key`s das ações são únicas e não colidem com teclas embutidas nem com o `open_key` de um serviço; um `open_key` também não pode ser uma tecla embutida

Teclas embutidas (nunca usáveis como `open_key` nem como `key` de ação): `0-9 j k g G f v V E M L P q r s S t m i ? : / n N W T J z D [ ] { } -`.

## JSON Schema (autocompletar no editor)

O `atlas init` escreve isto como a primeira linha do `atlas.yaml`; adicione-a a um arquivo existente (funciona com o YAML language server, a extensão YAML do VS Code e qualquer agente que a leia):

```yaml
# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json
```

O site serve o schema da última versão. Para fixar o schema do `atlas` que você tem instalado (uma versão mais nova ou mais antiga), grave-o em um arquivo e aponte a linha para ele:

```bash
atlas config schema > .atlas.schema.json   # depois: # yaml-language-server: $schema=.atlas.schema.json
```

## Exemplo completo

```yaml
# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json
name: shop
pre_command: bun install
env_files: [.env]

infra:
  compose_file: packages/infra/dev/compose.yml

services:
  database:
    port: 54321
    hide_logs: true
    critical: true
    critical_help: "Start OrbStack, then retry"

  redis:
    port: 63790
    hide_logs: true

  migrate:
    command: bun run db:migrate
    oneshot: true
    depends_on: { database: healthy }

  server:
    command: bun run dev:server
    port: auto
    health: http://localhost:${self.port}/health/live
    ready: { http: /health/ready }
    on_unhealthy: restart
    depends_on: { migrate: completed_successfully, redis: healthy }
    restart: on_failure
    open_key: a

  web:
    command: bun run dev:web
    port: auto
    env: { API_URL: "${server.url}" }
    depends_on: { server: healthy }
    open_key: w

  worker:
    command: bun run dev:worker
    restart: always
    max_restarts: 0

profiles:
  backend: [server, worker]
  front: [web]

actions:
  - key: c
    label: Run check
    command: bun run check
  - key: u
    label: DB refresh local
    command: bun run db:refresh-local
    pause_services: [server, worker]
    confirm: "Drops and recreates the local database. Continue?"
```
