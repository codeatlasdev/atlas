---
title: "Atlas Crew"
source: crew.md
source_sha: "7e86b19ef50f2f291c1ecdeba8a6268b596bffa5"
translation: machine
---

# Atlas Crew

O Atlas Crew roda agentes de IA 24 horas por dia em um servidor Linux seu, sem depender do seu laptop. Você instala o `atlas hostd` como um serviço systemd no servidor (um **crew server**); nele você recruta **crewmates**: agentes com nome, função, aparência, fila de tarefas, memória e automações. Os agentes (omp, Claude Code, Codex, OpenCode) rodam na sua própria assinatura ou chave de API; o Atlas Crew nunca chama uma API de modelo.

| Termo | Significado |
|---|---|
| **crew** | tudo o que você roda com o Atlas Crew; as configurações gerais do crew |
| **crew server** | uma máquina Linux que roda crewmates (`atlas crew install`) |
| **crewmate** | um agente com nome, função, engine do agente, modo de aprovação, aparência, memória e tarefas |
| **tarefa** | um prompt em que um crewmate trabalha, uma de cada vez por crewmate |
| **automação** | algo que inicia uma tarefa sozinho: um agendamento, um intervalo, um webhook, um evento do GitHub, uma mudança em arquivo, outro crewmate ou um serviço (`triggers` no protocolo) |

Seções: [Instalar um crew server](#instalar-um-crew-server) · [Fazer backup e mover crewmates](#fazer-backup-e-mover-crewmates) · [Autenticar os agentes](#autenticar-os-agentes) · [Crewmates](#crewmates) · [Tarefas e aprovações](#tarefas-e-aprovações) · [Automações](#automações) · [GitHub](#github) · [Telegram](#telegram) · [Ditado](#ditado) · [Respostas faladas e respostas por voz](#respostas-faladas-e-respostas-por-voz) · [Notificações push](#notificações-push) · [Política de notificações](#política-de-notificações) · [Desktop](#atlas-desktop) · [Mobile](#atlas-mobile) · [Ferramentas MCP](#ferramentas-mcp-para-o-agente) · [Modelo de segurança](#modelo-de-segurança) · [Solução de problemas](#solução-de-problemas) · [Aparência do crewmate](#aparência-do-crewmate) · [Teste end-to-end](#teste-end-to-end-em-systemd-real) · [Mapa do código](#mapa-do-código) · [Referência](#referência)

## Instalar um crew server

```sh
# 1. Uma vez, precisa de sudo no servidor
atlas crew install ubuntu@myserver.example.com

# 2. Autentique cada agente como o usuário crew (veja abaixo)
atlas crew login ubuntu@myserver.example.com claude

# 3. Adicione o servidor no Atlas Desktop (Atlas Crew → Configurações) ou acesse-o pelo Atlas Mobile, por um computador que você pareou
```

Requisitos:

- Um servidor Linux, x86_64 ou aarch64 (arm64: Graviton, Oracle A1, Hetzner CAX), com `systemd` e `sudo` (sudo sem senha quando você roda o comando de um terminal). Qualquer outra arquitetura é recusada, com uma mensagem que diz isso.
- Uma chave pública SSH na sua máquina: a que o próprio `ssh` oferece para aquele host (`ssh -G` lista os `IdentityFile`s do `~/.ssh/config` e os nomes padrão; uma chave com qualquer nome funciona). Ela é procurada antes de qualquer mudança no servidor.
- Acesso à internet no servidor **ou** na sua máquina (a versão é então baixada aqui e enviada por ssh), ou um `atlas` Linux da arquitetura do servidor (veja [Instalação offline](#instalação-offline)).

`atlas crew install <ssh-target>` faz, nesta ordem: uma verificação prévia que não muda nada e aponta **todos** os itens que faltam de uma vez (systemd rodando como PID 1, sudo, curl, tar, git, sha256sum, awk, useradd, ... cada um com o pacote que o contém); coloca o `atlas` em `/usr/local/lib/atlas-crew/atlas.new`; cria o usuário de sistema `atlas-crew` (diretório home `/var/lib/atlas-crew`); liga o binário em `<home>/.atlas/bin/atlas`; escreve e habilita `/etc/systemd/system/atlas-crew.service` (cada unit que a instalação controla, essa e as units auxiliares, é primeiro **desmascarada** se estava mascarada, com uma linha de etapa avisando, e escrita em um arquivo temporário que é movido sobre o caminho, então um symlink no caminho, inclusive uma máscara, é substituído e nunca escrito através dele; se o unmask for recusado, a instalação para e imprime o `sudo systemctl unmask <unit>` para rodar no servidor); troca o binário (um binário que já existia fica como `atlas.prev`), inicia o serviço e **espera até 60 s o hostd responder**, voltando para o `atlas.prev` se ele não responder (um binário que não sobe faz a instalação falhar e aponta para `atlas crew logs`; nunca é reportado como pronto); acrescenta a sua chave pública SSH ao `authorized_keys` do usuário crew. O serviço inicia no boot e reinicia em caso de falha.

### Adicionar um crew server no Atlas Desktop

O Atlas Desktop faz o mesmo no macOS, Linux e Windows, a partir de um formulário (endereço e porta, ou um servidor escolhido do `~/.ssh/config`) com o método de login definido logo de início:

- **Chave SSH** (o padrão quando este computador tem uma). O formulário mostra a chave que o `ssh` vai usar para esse endereço (`ssh -G`: um alias do `~/.ssh/config` tem a sua própria) e **Escolher outra…** abre um seletor de arquivo para qualquer chave privada; escolher `id_work.pub` significa `id_work`. A chave é passada como `-i … -o IdentitiesOnly=yes` a cada chamada ssh da instalação (`atlas crew install --identity <key>`, também em `atlas crew browsers install|status`), e fica salva em `crew-servers.json` (`identity`, um caminho, nunca a chave) para que o túnel, o relay do mobile e as Configurações usem a mesma depois de um reinício. Uma chave sem o `.pub` funciona: a chave pública é derivada dela (`ssh-keygen -y`).
- **Senha.** Você entra uma vez com a senha da conta, o Atlas adiciona a chave pública deste computador ao `authorized_keys` do servidor (uma chave é criada antes quando não há nenhuma; adicionar duas vezes não empilha cópias) e depois instala com a chave, então as conexões seguintes não pedem senha. A senha nunca aparece em linha de comando, no ambiente nem no disco: o `ssh` roda o próprio executável do Atlas Desktop como seu programa `SSH_ASKPASS` (`SSH_ASKPASS_REQUIRE=force`), e esse processo busca a senha em um endpoint local de uso único (um socket Unix em um diretório privado, um named pipe no Windows) que existe só durante aquela chamada ssh e atende no máximo algumas conexões. Ele responde apenas a um prompt de senha, nunca a uma pergunta de passphrase ou de host key. Um helper `.sh` ou `.cmd` foi rejeitado: ele guardaria a senha em um arquivo e não poderia ser um único programa em todos os sistemas operacionais.

Antes de instalar qualquer coisa, o formulário faz uma conexão (`first contact`) e confia em uma host key que este computador nunca viu, como `StrictHostKeyChecking=accept-new`; uma chave que **mudou** é recusada, com o comando que esquece a antiga. Toda falha diz o que é e o que fazer: uma chave recusada nomeia a chave e oferece a senha ou outra chave; um servidor fora do ar, mudo ou com o nome errado diz isso; um servidor que aceita só chaves leva você de volta à chave; um sudo que pede senha a pede; uma unit mascarada mostra a linha `hint:` que o CLI imprimiu (`atlas crew install` escreve `hint: …` no stderr quando conhece a correção). A última linha da própria ferramenta fica em **Detalhes**.

No Windows, `ssh` e `ssh-keygen` vêm do recurso opcional **Cliente OpenSSH** (Configurações → Sistema → Recursos opcionais → Adicionar um recurso, ou `Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0` em um PowerShell de administrador). Sem ele, o formulário avisa, com o comando, em vez de falhar mais tarde.

### Em um servidor que já roda crewmates

Servidores instalados antes da renomeação usavam o nome `atlas-bot`. Nada quebra e nada se perde:

- `atlas bot …` continua funcionando como alias de `atlas crew …` (oculto no `--help`), então os scripts existentes seguem rodando.
- Rode `atlas crew install <ssh-target>` de novo nesse servidor. Ele para, desabilita e remove o antigo `atlas-bot.service`, remove `/usr/local/lib/atlas-bot/`, instala o `atlas-crew.service` e **mantém os seus dados**.
- Se o usuário de sistema `atlas-bot` existir, ele é **reaproveitado**, nunca renomeado nem excluído: o diretório home dele (`/var/lib/atlas-bot`) guarda os seus crewmates, a memória e os segredos. O instalador avisa e imprime uma linha `user: <name>`. Servidores novos recebem `atlas-crew`.
- Na primeira inicialização, o hostd renomeia o armazenamento `<hostd dir>/bots/` para `<hostd dir>/crew/` (e o Atlas Desktop renomeia `~/.atlas/desktop/bot-hosts.json` para `crew-servers.json`). Se o antigo e o novo existirem, o novo vence e o antigo fica intocado, com uma linha de log.

Rode `atlas crew status <ssh-target>` depois para conferir.

### Comandos

| Comando | O que faz |
|---|---|
| `atlas crew install <ssh-target> [--yes] [--port N] [--identity KEY] [--binary PATH] [--browsers] [--voice] [--voice-model small\|base]` | instala ou migra um crew server (acima), x86_64 ou aarch64. `--port` para uma porta SSH fora do padrão; `--identity` entra com essa chave privada (`ssh -i`) e instala a chave pública dela para o usuário crew; `--binary` envia esse `atlas` Linux (da arquitetura do servidor) em vez de baixar a versão publicada correspondente a esta (também lido de `ATLAS_CREW_BINARY`); `--browsers` instala também os navegadores de captura ([Capturas](#capturas)) |
| `atlas crew update <ssh-target> [--version X] [--rollback] [--port N] [--binary PATH]` | coloca uma versão (padrão: a deste CLI) em um crew server, guarda o binário antigo como `atlas.prev`, reinicia, espera o hostd e volta atrás sozinho quando ele não responde; `--rollback` restaura o `atlas.prev` ([Atualizar um crew server](#atualizar-um-crew-server)) |
| `atlas crew uninstall <ssh-target> [--yes] [--port N]` | lista o que vai excluir (a home do crew, o número de crewmates e o tamanho), para e remove o serviço, o usuário crew (e o diretório home dele, ou seja, os seus crewmates) e `/usr/local/lib/atlas-crew`. Em um terminal, oferece uma exportação antes e pede para você digitar o nome do servidor; `--yes` pula as perguntas, mas ainda imprime o que foi excluído e confirma que sumiu; sem terminal e sem `--yes`, recusa. Recusa enquanto o usuário ainda tiver uma sessão de login; nunca encerra processos |
| `atlas crew export <ssh-target> [-o FILE] [--crewmate ID]… [--with-secrets] [--port N]` | grava um arquivo compactado com os crewmates ([Fazer backup e mover crewmates](#fazer-backup-e-mover-crewmates)) |
| `atlas crew import <ssh-target> <FILE> [--rename] [--port N]` | restaura um arquivo compactado em um servidor |
| `atlas crew status <ssh-target> [--port N] [--json]` | `systemctl status` do serviço mais `atlas hostd --status` como usuário crew, depois uma linha com a versão do atlas do servidor: atualizada, **atrás** deste CLI (rode `atlas crew update`), à frente ou desconhecida; depois uma linha por helper root (`atlas-crew-spawn`, `atlas-crew-provision`) **mais antigo que o hostd**, com `atlas crew install <ssh-target>` para corrigir. `--json` imprime um objeto: `service`, `hostd`, `atlas {server, cli, freshness}`, `helpers [{name, unit, reachable, version, state}]` e `fix` (os comandos, vazio quando nada está atrasado) |
| `atlas crew pause <ssh-target> [--port N]` | o kill switch: cancela toda tarefa em execução, segura as filas, ignora as automações. Roda `atlas hostd --crew-pause` no servidor como usuário crew ([Pausar e retomar](#pausar-e-retomar)) |
| `atlas crew resume <ssh-target> [--port N]` | inicia as filas de novo (`atlas hostd --crew-resume`) |
| `atlas crew logs <ssh-target> [-f] [--port N]` | últimas 200 linhas de `journalctl -u atlas-crew`; `-f` acompanha |
| `atlas crew login <ssh-target> <agent> [--port N]` | abre `ssh -t <crew-user>@<host> <agent-binary>` (com o mesmo `PATH` que a verificação de engine do Desktop usa: `~/.local/bin`, `~/.bun/bin`, `~/.npm-global/bin`, então um agente instalado ali é encontrado) para você concluir o login do próprio agente. `<agent>` é `omp`, `claude`, `codex` ou `opencode`; antes, o comando imprime a linha de instalação desse agente |
| `atlas crew pair <ssh-target> [--port N]` | pareia um celular direto com este crew server, de qualquer máquina que acesse o servidor por SSH: imprime um QR code, um código de 6 dígitos e o link (`atlas hostd --mobile-pair` como usuário crew; um código, 120 s). O celular guarda o servidor na lista de computadores, então o crew funciona com o seu computador desligado ([Atlas Mobile](mobile.md#parear-um-crew-server-sem-nenhum-computador-no-meio)) |
| `atlas crew browsers install <ssh-target> [--port N] [--identity KEY]` | instala o chromium e o webkit do Playwright para a ferramenta `capture` ([Capturas](#capturas)); idempotente. Nada do npm roda como root: o sudo é usado só em um `apt-get install` que o atlas monta sozinho |
| `atlas crew browsers status <ssh-target> [--port N] [--identity KEY]` | uma linha por item que falta (node anterior à versão 20 ou ausente, npm, runner, pacote ou versão do Playwright, cada navegador, um navegador que não inicia por falta de bibliotecas); diz que está pronto e sai com 0 quando nada falta, sai com 1 caso contrário |
| `atlas crew voice install <ssh-target> [--model small\|base] [--port N] [--identity KEY]` | compila o whisper.cpp fixado e baixa o modelo dele para o [ditado](#ditado); idempotente. Cada download é conferido contra um sha256 fixado antes de ser usado; o sudo só é usado para um `apt-get install` de cmake, um compilador C++, make e ffmpeg, quando faltam. `atlas crew install --voice` faz o mesmo |
| `atlas crew voice status <ssh-target> [--port N] [--identity KEY]` | uma linha por item que falta (binário, a versão dele, nenhum modelo, ffmpeg, um binário que não inicia); diz que está pronto e sai com 0 quando nada falta |
| `atlas crew toolchain sync <ssh-target> [PROJECT] [--channel C] [--component X]… [--target T]… [--dry-run] [--json] [--port N] [--identity KEY]` | instala a toolchain Rust que um projeto fixa no único `RUSTUP_HOME` compartilhado do servidor, uma vez para todos os crewmates ([Toolchains para crewmates](#toolchains-para-crewmates)). `PROJECT` é uma pasta com `rust-toolchain.toml` (padrão: a atual); `--channel`, `--component` e `--target` nomeiam a toolchain no lugar, que é o que uma tarefa parada imprime. Só o que a pasta não tem é instalado; `--dry-run` diz o que é e não muda nada; `--json` imprime o pin, o que faltava e o que rodou. O sudo só cria a pasta; a instalação roda como o usuário do crew e termina na auditoria do crew (`toolchain_synced`) |
| `atlas crew toolchain status <ssh-target> [PROJECT] [--channel C]… [--json] [--port N] [--identity KEY]` | as toolchains da pasta compartilhada, uma pasta em que um crewmate poderia escrever e (com um pin) o que ainda falta e o comando que resolve; sai com 1 quando o pin não é atendido ou a pasta é gravável |

### Um só caminho SSH

Toda chamada ssh a um crew server (todo comando `atlas crew`, a verificação de engine do Atlas Desktop, a instalação de agente e o terminal de login, o túnel do hostd e o relay que o Atlas Mobile usa) é montada por um único helper, `atlas_core::ssh::SshTarget`, a partir do endereço e da porta do servidor. Uma porta diferente de 22 é informada uma vez: `--port N` em qualquer comando `atlas crew`, ou na instalação no Atlas Desktop, que a guarda junto do servidor em `~/.atlas/desktop/crew-servers.json` (`"port": 2222`; sem `port` vale 22, e uma porta definida no `~/.ssh/config` ainda vale para um servidor adicionado antes de o campo existir). As pastas dos agentes (`~/.local/bin`, `~/.bun/bin`, `~/.opencode/bin`, `~/.npm-global/bin`) entram no `PATH` remoto na verificação, na instalação, no `atlas crew login` e no terminal de login, então um agente instalado pelo próprio instalador é encontrado em um comando ssh não interativo.

Clientes Windows: o OpenSSH para Windows não tem compartilhamento de conexão, então `ControlMaster`/`ControlPath`/`ControlPersist` só são passados no macOS e no Linux (lá cada chamada faz o próprio handshake); um script remoto é enviado sem aspas duplas na linha de comando, que a análise de argumentos do Windows estragaria. A chave SSH que o onboarding procura é a que o `ssh -G` lista para o host (os `IdentityFile`s do `~/.ssh/config` e os nomes padrão), não só `id_ed25519` e `id_rsa`.

### Instalação offline

Se o servidor não consegue baixar a versão (sem internet, ou atrás de um proxy que ele não tem configurado), `atlas crew install` e `atlas crew update` a baixam **na sua máquina** (com o seu `https_proxy` e as configurações do curl), conferem o `.sha256` e enviam o binário por ssh. Só se isso também falhar eles usam um `atlas` Linux que você colocou em `~/.atlas/remote/atlas-x86_64-linux` (x86_64) ou `~/.atlas/remote/atlas-aarch64-linux` (arm64); `--binary` sempre vence. A versão baixada é conferida com o `.sha256` antes de ser instalada.

## Atualizar um crew server

```sh
atlas crew update ubuntu@myserver.example.com                 # para a versão deste CLI
atlas crew update ubuntu@myserver.example.com --version 1.6.0 # para uma versão específica
atlas crew update ubuntu@myserver.example.com --rollback      # volta ao binário anterior à última atualização
```

`atlas crew status <ssh-target>` termina com a versão do atlas do servidor e avisa quando ela está **atrás** deste CLI (ou à frente, ou desconhecida porque o hostd não está rodando). Esse é o sinal para atualizar.

`atlas crew update` precisa do servidor já instalado (`atlas crew install`), de sudo sem senha e do mesmo host Linux x86_64 ou aarch64 da instalação. No servidor, nesta ordem:

1. Baixa o asset da versão para a arquitetura do servidor (`atlas-<version>-x86_64-unknown-linux-gnu.tar.gz` ou `…-aarch64-unknown-linux-gnu.tar.gz`), confere o `.sha256` e o coloca em `/usr/local/lib/atlas-crew/atlas.new`. Sem internet no servidor, envia o binário [offline](#instalação-offline); `--binary PATH` envia esse arquivo (sem verificação de versão nesse caso: qualquer hostd que responda é aceito).
2. Copia o `atlas` em execução para `atlas.prev`, move o `atlas.new` sobre o `atlas` e reinicia o `atlas-crew.service`.
3. Espera até 60 s o `atlas hostd --status` responder como usuário crew.
4. Se o hostd não responder, **restaura o `atlas.prev` e reinicia de novo sozinho**, depois termina com um erro dizendo que voltou atrás (o código de saída do comando é diferente de zero). Se nem o binário antigo subir, ele diz isso e aponta para `atlas crew logs`.

**O que um rollback não leva.** Um hostd mais antigo ignora os arquivos que não conhece e os deixa como estão: grupos, equipes, o lugar de um crewmate e a política de uma equipe voltam intactos quando você atualiza de novo. O que ele não faz é aplicá-los: as regras de uma equipe não valem em um hostd mais antigo, então ponha as regras que precisam sobreviver a um rollback no escopo do crew, do projeto ou do crewmate ([Organização](#organização-equipes-cartas-e-reporta-a)).

`--rollback` faz os passos 2 e 3 com o `atlas.prev` explicitamente; o binário que ele substitui vira o novo `atlas.prev`, então rodar duas vezes volta ao ponto de partida. Falha com uma mensagem clara quando não há `atlas.prev`.

5. **Atualiza o runner de captura**, depois que o novo hostd sobe, em um servidor que já tem os [navegadores de captura](#capturas) (`/usr/local/lib/atlas-crew/capture/runner.mjs` existe): `runner.mjs` e `detectors.mjs` são reescritos como usuário crew, do mesmo jeito que o `atlas crew browsers install` os escreve. Sem root, sem npm, sem download de navegador; o pacote e o lock dele não são tocados (eles andam com o `atlas crew browsers install`, que o `atlas crew browsers status` pede quando o Playwright fixado difere). Um servidor sem o runtime de captura fica como está (um que ainda o tem na home do crew, de antes do [#693](https://github.com/codeatlasdev/atlas/issues/693), o vê movido pelo `atlas crew browsers install`), e o `--rollback` mantém o runner que já tem. Sem esse passo, um hostd novo pediria os [detectores de UI](#detectores-de-ui-temporário) a um runner antigo, não receberia achados e falharia todo cenário do UI gate; se isso acontecer, o erro diz `this server's capture runner predates the UI detectors` e indica a correção (`atlas crew update` ou `atlas crew browsers install`).

Só `/usr/local/lib/atlas-crew/` muda, mais os dois arquivos do runner de captura acima quando existem. A home do crew (crewmates, memória, segredos, `crew.json`) nunca é tocada, e a atualização nunca chama pause nem resume: a flag de pausa fica no `crew.json` e o hostd a lê de novo ao iniciar, então **um crew pausado continua pausado**. A reinicialização é uma reinicialização do daemon: uma tarefa que estava rodando volta ao início da fila e roda de novo, marcada como `resumed` (após 2 reinícios ela falha), e as tarefas na fila são retomadas quando o hostd volta ([O que sobrevive a um reinício](#o-que-sobrevive-a-um-reinício)). Pause o crew antes (`atlas crew pause`) se você não quer uma tarefa cortada no meio e rodada de novo.

### Servidores arm64

Servidores Graviton, Oracle Ampere A1 e Hetzner CAX funcionam do mesmo jeito: `atlas crew install` e `atlas crew update` leem `uname -m` no servidor (`x86_64` ou `aarch64`/`arm64`) e baixam o asset correspondente. Qualquer outra arquitetura é recusada antes de mudar qualquer coisa. O build aarch64 é só o CLI (é o que um crew server roda); ele é compilado no Ubuntu 22.04, então roda em glibc 2.35 ou mais nova (Ubuntu 22.04, Debian 12).

## Fazer backup e mover crewmates

```sh
atlas crew export ubuntu@myserver.example.com                      # atlas-crew-myserver.example.com-<date>.tar.gz aqui
atlas crew export ubuntu@myserver.example.com -o aria.tar.gz --crewmate <id> --with-secrets
atlas crew export ubuntu@myserver.example.com -o alpha.tar.gz --group <group id>   # um grupo do crew e seus membros
atlas crew import ubuntu@newserver.example.com aria.tar.gz [--rename]
```

`export` roda `atlas hostd --crew-export` no servidor como usuário crew e devolve um único `.tar.gz` por SSH. Ele lê os arquivos diretamente, então funciona com o serviço parado, e nunca sobrescreve um arquivo local (`-o` indica outro nome). O comando lê o arquivo compactado de volta e lista os crewmates que há nele. Um servidor cujo `atlas` é anterior a este recurso avisa; rode `atlas crew install <ssh-target>` para atualizá-lo.

| No arquivo compactado | Observações |
|---|---|
| `manifest.json` (sempre o primeiro) | `format` (`1`; `2` quando leva um grupo do crew; `3` quando leva uma equipe ou o `org.json` de um crewmate), `atlas_version`, `created_at`, se tem segredos, os ids e nomes dos crewmates e `groups` (id e nome) |
| `groups/<id>.json` | o arquivo de um grupo do crew (só no formato 2): nome, repositórios e toda chave que uma versão posterior acrescentou |
| `groups/<id>/instructions.md`, `defaults.json` | o que o grupo dá aos seus membros; `groups/<id>/secrets.json` só com `--with-secrets` |
| `groups/<id>/teams/<equipe>.json` | uma equipe de um grupo exportado (só no formato 3); o arquivo de política dela não é levado, e o manifesto nomeia as equipes que tinham um |
| `crew/<id>/group.json` | a participação de um membro de um grupo exportado |
| `crew/<id>/org.json` | a equipe, o `reports_to` e a carta de um membro (só no formato 3) |
| `crew.json` | as configurações gerais do crew; `paused` nunca é levado |
| `crew/<id>/crewmate.json` | definição e automações, escritas no formato atual (um servidor instalado como Atlas Bot exporta com os nomes novos) |
| `crew/<id>/memory.md`, `tasks.jsonl`, `usage.jsonl`, `usage-<date>.jsonl.gz` | memória, histórico de tarefas, uso (o arquivo ativo e o histórico rotacionado) |
| `crew/<id>/secrets.json` | **só com `--with-secrets`** |

- **Segredos são opcionais.** Sem `--with-secrets`, o arquivo compactado não tem `secrets.json`, e uma automação de webhook (cujo token é uma credencial) chega com o token apagado e **desabilitada**; crie um novo webhook depois da importação. Com `--with-secrets`, o arquivo guarda credenciais em texto claro: ele é gravado com permissão 0600 e o comando avisa. Proteja-o e exclua-o quando terminar.
- **Nunca exportados:** o checkout `work/`, a sessão salva do agente (`session.json`), os arquivos de "já visto" do GitHub e os arquivos de login dos agentes (ficam fora dos dados do crew). Depois de uma importação, rode `atlas crew login <ssh-target> <agent>` no novo servidor.
- **Entre servidores.** O arquivo compactado é um `tar.gz` simples de texto, então ele se move entre servidores x86_64 e arm64 e entre versões do Atlas que leem o mesmo `format`.

`import` confere o manifesto na sua máquina primeiro, depois envia o arquivo; o servidor não grava nada até todas as verificações passarem.

- **Formato desconhecido.** Um arquivo compactado com um `format` que esta versão não lê é recusado por inteiro ("update atlas").
- **Colisões de id.** Um id de crewmate que já existe no servidor é recusado, e nada é importado. `--rename` dá novos ids aos crewmates em colisão; uma automação que dispara depois de um crewmate e seguia um deles passa a seguir o novo id. As automações importadas começam do zero (`last_fired` apagado).
- **Grupos.** `export --group <id>` (repita para vários) grava o grupo e seus membros; uma exportação do servidor inteiro grava todos os grupos; `--crewmate` sozinho não grava grupo, então esses crewmates chegam no grupo padrão. Um arquivo com grupo é do formato 2: um Atlas mais antigo o recusa ("atualize o atlas") em vez de descartar o grupo. A importação recria o grupo com seus membros. Um id ou nome de grupo (sem diferenciar maiúsculas) que já existe no servidor recusa a importação, e `--rename` dá ao grupo um novo id quando o id está em uso e o nome `<nome> (2)` quando o nome está em uso (só muda o que colide). O arquivo de um grupo não leva segredo; os segredos dele viajam só com `--with-secrets`.
- **Configurações.** O `crew.json` só é restaurado em um servidor que não tem nenhum: um crew em funcionamento mantém as próprias configurações e o próprio estado de pausa.
- **Caminhos seguros.** Uma entrada que não é `manifest.json`, `crew.json`, `groups/<id>.json`, `groups/<id>/<instructions.md, defaults.json ou secrets.json>` nem `crew/<id>/<one of the files above>` (um `..`, um caminho absoluto, aninhamento) faz o arquivo compactado inteiro ser recusado.

## Autenticar os agentes

Os agentes são instalados e autenticados como o usuário crew. `atlas crew login <ssh-target> <agent>` imprime a linha oficial de instalação e abre a sessão de login:

| Agente | Linha de instalação (rode como usuário crew) |
|---|---|
| omp | `curl -fsSL https://omp.sh/install \| sh` |
| Claude Code | `curl -fsSL https://claude.ai/install.sh \| bash` |
| Codex | `npm_config_prefix="$HOME/.npm-global" npm install -g @openai/codex` |
| OpenCode | `curl -fsSL https://opencode.ai/install \| bash` |

O `PATH` da unit já inclui `~/.atlas/bin`, `~/.bun/bin`, `~/.local/bin`, `~/.opencode/bin` e `~/.npm-global/bin`. Um crewmate também pode usar um provedor personalizado (o seu próprio gateway) definido nas configurações dele; as chaves vão para o `secrets.json` dele ([Modelo de segurança](#modelo-de-segurança)).

### Entrar pelo celular

Sem nenhum PC ligado, um celular pareado com o crew server autentica um engine por conta própria (Configurações do Crew → **Engine sign-in**, ou **Sign in here** em um card "Sign in to …"). `crew_engine_login {engine}` abre um terminal como usuário crew que roda só o comando de login desse engine, e `crew_engine_status {refresh?}` informa por engine `signed_in`, `needs_signin`, `not_installed` ou `unknown`:

| Engine | Terminal de login | Verificação de status (rode como usuário crew) | Um login expirado aparece como |
|---|---|---|---|
| Claude Code | `claude auth login` | `claude auth status` (código de saída 1 = sem login) | `Please run /login`, `Not logged in`, `Login expired`, `OAuth token has expired`, `Invalid API key` |
| Codex | `codex login --device-auth` (um código para digitar no celular: o servidor não tem navegador) | `codex login status` (código de saída 1, `Not logged in`) | `Please log out and sign in again` (refresh token expirado, reutilizado ou revogado) |
| omp | `omp login` (seletor de provedor) | `omp auth export` (linhas de credenciais) | `No API key for provider: …` |
| OpenCode | `opencode auth login` | `opencode auth list` | `ProviderAuthError`, `Unauthorized` |

Fontes: a documentação e o código dos próprios CLIs (`code.claude.com/docs/en/cli-reference` e `/errors`, `openai/codex` `codex-rs/cli` e `codex-rs/login`, `omp.sh/docs` e `oh-my-pi` `docs/providers.md`, `opencode.ai/docs/cli/providers`). A tabela é `crew/engine_login.rs` (`ENGINES`), a única lista do que um celular pode iniciar: qualquer outro nome é recusado (`unknown engine`), então o escopo que o celular tem (`act`) não vira um shell. Uma tarefa que falha com o texto do próprio engine passa o engine para `needs_signin` sem executar nada, e o servidor envia por push `{"ev":"crew_engine_auth","engine","state":"needs_signin","crewmate"}` (`crewmate` é `null` para o login do próprio usuário crew) a todo cliente; um celular com o escopo `read` também o recebe, inclusive atrás do relay de um Mac (embrulhado em `crew_event`). Nenhum app age sobre esse push ainda: a tela de configurações lê o `crew_engine_status` toda vez que abre. O terminal de login é auditado (`engine_login_started`, com quem pediu), nunca as teclas digitadas. Atrás do relay de um Mac, o status funciona e o login não (terminais nunca passam pelo relay): pareie o celular com o crew server.

## Crewmates

Você gerencia crewmates pelo Atlas Desktop, pelo Atlas Mobile, pelo Telegram ou pelo protocolo do hostd ([Referência](#referência)). Um crewmate tem:

- **name**: de 1 a 40 caracteres.
- **role**: até 2000 caracteres, adicionado antes de cada tarefa como contexto.
- **agent**: `omp`, `claude`, `codex` ou `opencode`, com modelo e provedor opcionais.
- **mode** (`approval` em versões antigas): `ask`, `edits` ou `bypass`; veja [Modos de permissão](#modos-de-permissão). Onde funciona depende de como o crewmate roda. Em um terminal (sem `engine` definido), o Claude Code e o Codex perguntam pelo hook deles, e o omp por uma extensão de aprovação que o Atlas grava na pasta do crewmate (nega por padrão: um erro ou timeout nega a chamada). Com um `engine` headless, só `claude` e `omp` conseguem perguntar; os engines `codex` e `opencode` rodam sem supervisão, então o servidor aceita só `bypass` para eles (`approval_supported: false` em `crewmate_list`).
- **project**: uma URL Git (clonada uma vez por servidor e baixada com checkout como uma worktree por crewmate) ou um caminho no servidor. Pasta de trabalho padrão: `<crewmate dir>/work`.
- **memory**: um arquivo markdown (até 64 KiB) que o agente lê e edita entre tarefas.
- **look**: veja [Aparência do crewmate](#aparência-do-crewmate).
- **automations**: veja [Automações](#automações). As rotinas agendadas antigas (cron de 5 campos) viraram automações de agendamento (veja [Um portão na frente de cada início](#um-portão-na-frente-de-cada-início)).

Configurações do crew (`crew_settings_get` / `crew_settings_set`): `short_replies` (ativado por padrão) resume respostas longas, opcionalmente com `short_replies_model`; `max_agents` (padrão 4, no mínimo 1) é quantos agentes o servidor roda ao mesmo tempo; `agent_memory_max` (em bytes, no mínimo 64 MiB, `0` volta ao padrão) é a memória que um agente pode usar ([abaixo](#um-usuário-linux-por-crewmate)); `default_approval` e `allow_bypass` ([Modos de permissão](#modos-de-permissão)). `crew_settings_get` também retorna `memory_cap`: `{available: true, bytes}` ou `{available: false, reason}`. Ficam salvas em `<hostd dir>/crew.json`.

Um novo crewmate começa com uma conversa curta de configuração (projeto, role, login do engine) no chat dele.

### Grupos

Um crew server pode rodar os crews de vários projetos. Um **grupo** é o crew de um projeto em um servidor: um nome, os repositórios do projeto e os membros. Um crewmate está em um grupo ou em nenhum; quem está em nenhum está no **grupo padrão**, que não tem arquivo, então um servidor que nunca criou um grupo funciona exatamente como antes e não precisa de migração. Um grupo vive em um servidor; o Atlas Desktop e o Atlas Mobile listam os grupos de todos os servidores lado a lado, cada um com o nome do seu servidor. Os times ([#698](https://github.com/codeatlasdev/atlas/issues/698)) serão construídos dentro de um grupo. Projeto: [crew-groups.md](../architecture/crew-autonomous-organizations/crew-groups.md).

- **Arquivos, não campos.** `<hostd dir>/groups/<id>.json` (id, nome, `projects`: URLs https de repositório normalizadas como `public_url`, `created_at`; 0600) e `<hostd dir>/crew/<id do crewmate>/group.json` (`{"group": "<id>"}`). Nenhum dos dois é campo de `crew.json` ou `crewmate.json`, então um hostd revertido para uma versão anterior aos grupos os deixa, e a cada membro, como estão.
- **Nomes.** De 1 a 40 caracteres, únicos no servidor sem diferenciar maiúsculas.
- **Excluir** é recusado enquanto o grupo tem membros (`crew.group.not_empty`): mova-os para fora com `crewmate_set_group` primeiro.
- **Os repositórios delimitam o grupo.** Um grupo com `projects` mantém seus membros dentro deles: `crewmate_update` com um `project` Git, `crewmate_triggers_set` e um card `add_trigger` que o dono aceita são recusados com `crew.group.project_outside` (`args: {group, project}`, a URL normalizada do repositório) quando o repositório não é um deles, e `crewmate_set_group` também é recusado para um crewmate cujo projeto ou automações do GitHub já estão fora. Os repositórios são comparados como URLs normalizadas (`git@github.com:o/r.git`, `.git` e maiúsculas não importam); um projeto de pasta não nomeia repositório e nunca é delimitado. Todo evento do GitHub é conferido com o grupo do crewmate da automação antes de uma tarefa entrar na fila, tanto pelo poll quanto por uma entrega de webhook: um evento de outro repositório (uma automação que estava dentro do grupo quando foi criada e depois os repositórios do grupo mudaram) não inicia nada e deixa uma linha de auditoria `trigger_skipped` no crewmate com `reason: "repo_outside_group"`, `repo`, `trigger_id` e `group`; o poll o marca como visto, então ele não é auditado de novo. Um grupo sem `projects`, e o grupo padrão, não delimitam nada, como antes. O dono edita os repositórios de um grupo no Atlas Desktop (o cabeçalho do grupo na barra lateral do Crew) e no Atlas Mobile (o cabeçalho do grupo na aba Crew), ou com `group_update`.
- Toda mudança é auditada (`group_created`, `group_updated`, `group_deleted` no crew; `config_changed` com `field: "group"` no crewmate) e enviada como `group_changed`, também quando um crewmate membro é excluído. O processo de um crewmate não pode ler nem alterar grupos (`crew.group.forbidden`).

**O que um grupo dá aos seus membros** ([#805](https://github.com/codeatlasdev/atlas/issues/805), a capacidade `group_config`). Cada item é um arquivo próprio em `<hostd dir>/groups/<id>/`, então um segredo nunca fica no arquivo que `group_list` lê e um renome nunca disputa com a escrita de um segredo.

- **Instruções** (`groups/<id>/instructions.md`, `group_instructions`, `group_instructions_set {id, text}`, até 10000 caracteres, texto em branco as remove). Quando o prompt de uma tarefa é montado, o texto do grupo vai antes da função do membro, inteiro: não conta nos 2000 caracteres da função, e a próxima tarefa de cada membro lê o texto novo sem mudar nenhuma função. As regras que pertencem ao repositório ficam no `AGENTS.md` dele; as instruções levam só o que a crew precisa. Um crewmate sem grupo não recebe nada.
- **Segredos** (`groups/<id>/secrets.json`, 0600, `group_secrets {id}` lista os nomes, `group_secret_set {id, key, value}`, `group_secret_delete {id, key}`). Os nomes são nomes de variável de ambiente (até 100 por grupo, valor de até 16 KiB). O agente de cada membro os recebe no ambiente; **um segredo do próprio membro com o mesmo nome vence**. Nenhum comando devolve um valor, e ele não aparece em nenhuma linha da auditoria (`group_secret_set` e `group_secret_deleted` citam o segredo e o grupo, nunca o valor), em nenhum evento nem em nenhuma exportação: `atlas crew export` leva `groups/<id>/secrets.json` só com `--with-secrets`, como o de um crewmate. A auditoria de um crewmate oculta os valores do grupo como oculta os seus. Para o GitHub App, um segredo do grupo conta como `GITHUB_TOKEN` do próprio crewmate: um membro que recebe um do grupo não usa a identidade do App.
- **Padrões para novos membros** (`groups/<id>/defaults.json`, `group_defaults_set {id, defaults: {mode?, engine?, authors?}}`): o modo de permissão, a engine e seu modelo, e os `authors` que uma automação `github` do membro recebe quando não cita nenhum. `crewmate_create {…, group}` põe o novo crewmate nesse grupo (`crew.group.not_found` para um grupo que não existe) e preenche só o que o pedido deixou de fora; um pedido que cita um modo ou uma engine a mantém (a mesma engine sem modelo recebe o do grupo). Os padrões são conferidos quando definidos, pelas regras do `crewmate_create` (um modo sob o qual a engine consegue perguntar, `bypass` só quando a crew permite, tipos de autor conhecidos). **Nunca retroativo:** um membro existente mantém suas configurações quando os padrões mudam; os autores de automação que um membro recebeu ficam no `defaults.json` dele.
- Toda mudança é auditada (`group_updated` com `field` `instructions` (as contagens de caracteres, não o texto) ou `defaults`, `group_secret_set`, `group_secret_deleted`) e enviada como `group_changed`. No celular, ler é `read` e alterar é `act`; um segredo é enviado depois do Face ID, como o que um card pede. O Atlas Desktop (a engrenagem no cabeçalho do grupo na barra lateral da Crew) e o Atlas Mobile (o cabeçalho do grupo na aba Crew) editam os três, só quando `info.caps` lista `group_config`. O processo de um crewmate não pode usá-los (`crew.group.forbidden`).

### Organização: equipes, cartas e reporta a

Um grupo é a organização de um projeto ([#698](https://github.com/codeatlasdev/atlas/issues/698), capacidade `crew_org`; projeto: [organization.md](architecture/crew-autonomous-organizations/organization.md)). Dentro dele você diz quem trabalha com quem:

- **Missão.** Um grupo tem uma `mission` opcional (no máximo 500 caracteres, `group_update {id, mission}`; `""` a tira).
- **Equipes.** Uma **equipe** é um subconjunto dos crewmates de um grupo, com nome, missão e política (`team_create {group, name, mission?}`, `team_update {id, name?, mission?}`, `team_delete {id}`, recusado com `crew.team.not_empty` enquanto tiver membros). Até 20 por grupo, nomes únicos no grupo sem diferenciar maiúsculas. Um crewmate está em **no máximo uma** equipe, e uma equipe nunca cruza grupos. **Só um grupo de verdade tem equipes**: um crewmate do grupo padrão não tem nenhuma, então crie um grupo e mova o crewmate para lá primeiro (`crew.org.no_group` diz isso).
- **Reporta a e carta.** `crewmate_org_set {id, team?, reports_to?, charter?}` define a equipe de um crewmate, o crewmate a quem ele reporta (do mesmo grupo, sem ciclos, uma cadeia de no máximo 8 gestores) e a **carta** dele: uma `mission`, `owns` (até 20 padrões de caminho) e `escalation` (quando parar e perguntar, a quem). `null` tira uma chave. Só o dono define: a conexão do próprio crewmate é recusada (`crew.org.forbidden`).
- **O prompt.** A próxima tarefa de um crewmate que tenha qualquer um desses dados começa com um bloco curto depois das instruções do grupo e antes do papel: o grupo e a missão, a equipe, a quem reporta e quem gerencia (outros crewmates por id, com o nome como rótulo entre aspas) e a carta. Um crewmate sem nada recebe o prompt de sempre. O texto diz como é a estrutura e não concede nada.
- **`reports_to` não é permissão.** Uma ligação **não** deixa um gestor passar trabalho aos seus subordinados, nem o contrário: a [delegação](#delegação) continua sendo a seção `delegation` da política do crew, do dono, e um par que nenhuma regra cita é seguro. As configurações do crewmate têm dois botões explícitos (`crewmate_org_allow_delegation {id, to: "reports" | "manager"}`) que escrevem pares `allow` nessa seção, auditados como `config_changed` com quem fez. Um celular não pode (é uma escrita de política).
- **Política da equipe.** Uma equipe tem seu próprio arquivo de política, `<hostd dir>/crew/policy/teams/<id da equipe>.json`: o mesmo formato do crew, só com `rules` e `budget` (`crew_policy_set {scope: "team", id}`; `crew_policy_get {scope: "team", id}`). Vale para **todos os membros**, além da do crew, da do projeto e da do crewmate: vence a regra mais restritiva e o orçamento de um membro é o mais estreito entre crew, equipe e crewmate. Uma tarefa que um membro delega fica presa às regras da equipe dele como a qualquer outra regra. As configurações de um crewmate mostram a política da equipe, só leitura; `crew_policy_get {scope: "crewmate"}` a traz como `team`. Um arquivo de política de equipe ilegível segura toda chamada dos membros (`policy.unreadable`) até ser escrito de novo, e o mesmo vale para um membro cujo próprio lugar não pode ser lido (seu `org.json`, sua participação no grupo ou o arquivo da equipe): as regras da equipe podem valer, então uma pessoa é consultada. **O hostd nunca apaga o arquivo de política de uma equipe**: apagar uma equipe (ou o grupo dela) o deixa no disco; ids de equipe nunca se repetem, então o que sobra não vale para ninguém e suas regras continuam recuperáveis.
- **Arquivos, não campos.** As equipes são `<hostd dir>/groups/<id do grupo>/teams/<id da equipe>.json`, o lugar de um crewmate é `<hostd dir>/crew/<id do crewmate>/org.json` (`{team?, reports_to?, charter?}`), a missão de um grupo é uma chave do arquivo dele. Nada disso está no `crew.json`, no `crewmate.json` nem no `group.json`. Na leitura, uma equipe só vale enquanto o arquivo dela está no grupo atual do crewmate, e um gestor só enquanto é do mesmo grupo e não está em um ciclo; o resto é lido como ausente e **fica no arquivo**, então mover um crewmate para outro grupo ou excluir o gestor dele não muda nada no disco, e voltar restaura o lugar.
- **Rollback.** Um hostd de uma versão anterior a esta deixa todos esses arquivos como estão e os lista de novo quando você avança, mas não lê `policy/teams/`: **as regras de uma equipe não valem em um hostd mais antigo**. Ponha as regras que precisam sobreviver a um rollback no escopo do crew, do projeto ou do crewmate.
- **Exportar e importar.** A exportação de um grupo (`atlas crew export --group <id>`) leva as equipes e o lugar de cada membro (arquivo no formato 3, que um atlas mais antigo recusa com "atualize o atlas"); `--rename` dá ids novos às equipes e aos crewmates e as ligações acompanham. O arquivo de política de uma equipe não viaja: defina-o no servidor novo. `atlas hostd --crew-import` nomeia cada equipe que tinha regras onde foi exportada, para você saber quais chegam sem elas.
- Toda mudança é auditada (`team_created`, `team_updated`, `team_deleted` no log do crew; `config_changed` com `field: "org"` no crewmate) e enviada como `group_changed` e `crewmate_updated`. As entradas de `crewmate_list` trazem `org` só para um crewmate que tem lugar, as de `group_list` trazem `mission` e `teams` (cada uma com os membros e um resumo da política). No celular, ler é `read` e mudar é `act`, com uma exceção que protege suas regras: o celular não pode tirar um crewmate de uma equipe (nem do grupo dela, nem trocar para outra equipe) quando essa equipe tem regras ou um orçamento, e não pode apagar uma equipe assim (`crew.org.policy_bound`: "mude isso no desktop"). Cada uma dessas mudanças é auditada com quem pediu (`by`, `actor`). Equipes e cartas só levam as chaves que esta versão conhece: um cliente ou um arquivo importado não pode plantar outras.

O Atlas Desktop mostra isso em uma quarta visão do Crew, **Organização**: uma faixa por grupo, uma coluna por equipe, os crewmates posicionados por a quem reportam, com o que cada um faz agora, e as delegações em andamento como linhas tracejadas (as setas do teclado seguem as linhas; um modo de lista mostra o mesmo como tópicos). O cabeçalho do grupo tem o botão de equipes (missão, equipes, política da equipe) e as configurações de um crewmate têm uma seção Organização. O Atlas Mobile tem uma página **Organização** na aba Crew (tópicos por grupo e equipe, com a mesma edição exceto a política) e uma linha Organização no perfil de um crewmate.

### Vagas de agente e limites de memória por grupo e por crewmate

O `max_agents` do servidor é repartido por grupo, e o limite de memória por crewmate (capacidade `crew_limits`).

- **Vagas.** Um grupo pode ter `max_agents` (`group_update {id, max_agents}`, no mínimo 1; `0` tira o limite). Uma tarefa ocupa uma vaga do servidor e uma do grupo dela: um grupo limitado a 2 nunca roda um terceiro agente, e os outros mantêm as vagas deles. Todo crewmate que está em nenhum grupo, ou em um grupo sem `max_agents`, divide o que os grupos limitados deixam (o `max_agents` do servidor menos a soma dos deles; nada, se eles ficam com tudo, e então essas tarefas esperam). O servidor recusa limites que não cabem, dos dois lados (o de um grupo subindo, o do servidor descendo) com o erro codificado `crew.group.slots_over_server {sum, server}`, e não grava nada; o `crew_settings_get` traz `group_slots`, a soma.
- **O que uma tarefa em espera diz.** `waiting_for: "group busy"` quando as vagas do grupo dela estão ocupadas e o servidor tem espaço (um grupo tão grande quanto o limite inteiro do servidor, e um servidor sem grupo limitado, dizem `"server busy"` como antes). Subir um limite inicia as tarefas em espera na hora.
- **Memória.** Um grupo pode ter `agent_memory_max` (`group_update`, em bytes, no mínimo 64 MiB, `0` tira o limite) e um crewmate o próprio `memory_max` (`crewmate_limits_set {id, memory_max}`, mesmas regras; listado como `limits` no `crewmate_list`, guardado em `crew/<id>/limits.json`, nunca um campo do `crewmate.json`). O limite do agente é o do crewmate, senão o do grupo dele, senão o do servidor (`agent_memory_max`, ou o padrão calculado), escrito como o `memory.max` do leaf na hora (o de um agente que está rodando também). A morte pelo kernel diz qual configuração definiu o limite: **"ran out of memory (cap 1.5 GiB); raise the crewmate's memory_max"**, `raise the group's agent_memory_max` ou `raise agent_memory_max`.
- **A soma.** O `crew_settings_get` traz `memory_budget: {caps_sum, mem_total, over}`: os limites dos agentes que podem rodar ao mesmo tempo, somados (de cada grupo, os `max_agents` maiores limites dos membros, nunca mais que o `max_agents` do servidor; crewmates arquivados não contam), ao lado da memória da máquina (`null` onde o hostd não consegue ler) e `over` quando a soma é maior. As configurações no desktop e no celular mostram isso e avisam. Os limites são por agente: nada impede dois agentes que chegam ambos ao deles.
- Um grupo exportado para outro servidor não leva nenhum dos limites (eles são dimensionados para o servidor que o guarda).

### Várias tarefas de um crewmate ao mesmo tempo

Um crewmate roda uma tarefa por vez, a menos que tenha `concurrency` (`crewmate_limits_set {id, concurrency}`, de 1 a 8, padrão 1; `0` tira o limite; guardado em `crew/<id>/limits.json`, listado em `limits`; só para um crewmate com projeto Git, senão `hostd.invalid_argument`). Com `concurrency: N`, até N tarefas dele rodam ao mesmo tempo, e cada uma trabalha em **um worktree próprio**, `<pasta do crewmate>/tasks/<id da tarefa>` (`/var/lib/atlas-cm/<slug>/tasks/<id da tarefa>` para um crewmate que roda como o próprio usuário, criado pelo git do crewmate no clone dele; o provisionamento cria `tasks/`), um worktree ligado ao clone do crewmate na base da tarefa, em uma branch `atlas/<id do crewmate>/task-<id da tarefa>/<base>`. Nenhuma tarefa vê a branch nem as mudanças não commitadas de outra. Quando a tarefa termina (done, failed ou cancelled) o worktree dela é removido e o que ela deixou (edições, arquivos novos, commits que nenhum remote tem) fica em `crew/<id do crewmate>/leftover-<id da tarefa>` e é auditado (`leftover_saved`), nunca descartado. Uma tarefa que um restart interrompeu retoma no worktree dela. Compartilhados pelas tarefas: o arquivo de memória e os segredos do crewmate. Um crewmate com `concurrency: 1` continua na sua única árvore, e cada tarefa começa limpa na base dela ([acima](#uma-árvore-limpa-para-cada-tarefa)).

- **Vagas.** Cada tarefa concorrente ocupa uma vaga do servidor e uma do grupo, como qualquer agente: com `max_agents` atingido a próxima espera (`waiting_for: "server busy"`, ou `"group busy"`).
- **Memória.** O leaf do crewmate guarda todos os agentes dele, então o `memory.max` é o limite (o dele, o do grupo ou o do servidor) vezes `concurrency`; o `memory_budget` conta assim. Uma morte por falta de memória encerra todos os agentes do leaf e informa esse total.
- **Sem serviços.** Dois `atlas dev` do mesmo repositório em um servidor são uma questão em aberto ([#695](https://github.com/codeatlasdev/atlas/issues/695)): até ser respondida, uma tarefa que roda ao lado de outras é instruída a não iniciar serviços.
- O `crewmate_list` traz `running_tasks` (todas as tarefas em execução, a mais antiga primeiro) enquanto mais de uma roda; `running_task` continua sendo a mais antiga. Pausar um crewmate ou o grupo dele cancela todas.

## Tarefas e aprovações

Uma tarefa é um prompt (e, opcionalmente, [imagens](#imagens-nas-tarefas)). Origens: `mobile`, `desktop`, `telegram`, `routine`, `trigger`. Um crewmate roda uma tarefa por vez (em um pty ou como turnos de engine headless); as demais ficam na fila. Uma tarefa espera na fila enquanto o crewmate dela roda outra e também enquanto o servidor já roda `max_agents` agentes (a tarefa mostra `waiting_for: "server busy"`, ou `"group busy"` quando são as [vagas do grupo](#vagas-de-agente-e-limites-de-memória-por-grupo-e-por-crewmate) que estão ocupadas, e o chat também); uma tarefa que só espera por você (um login do GitHub, um card de ação) não ocupa vaga de agente. O checkout do projeto faz parte da tarefa: cada chamada `git` tem prazo de 120 s e é encerrada junto com os processos que iniciou, o lock de checkout é por repositório (dois repositórios fazem checkout ao mesmo tempo) e cancelar a tarefa durante o checkout a interrompe e nunca inicia o agente. Uma tarefa termina em `done`, `failed` ou `cancelled`, com limite rígido de 2 horas (o agente e os processos que ele iniciou são encerrados ao passar disso). Os prompts têm de 1 a 20000 caracteres (contados como caracteres, não bytes; os maiores são recusados, inclusive pelo Telegram), e nomes e roles têm o mesmo limite. Enquanto trabalha, os passos que o agente reporta aparecem ao vivo no chat, agrupados sob o título que ele mesmo definiu.

Uma tarefa também pode parar e esperar por **você** (`waiting_action`): conectar o GitHub, fornecer um segredo, responder a uma pergunta, escolher uma opção, fazer o login de um engine, decidir sobre um trabalho que as [proteções](#proteções-contra-o-próprio-agente) recusaram ou mostrar uma [tarefa de UI](#tarefas-de-ui-e-prova) que voltou sem prova. As respostas passam por `crewmate_action_answer`; todo card de escolha (uma ação `choose` e uma pergunta `ask_user`) termina com uma opção **Outro…** que o Desktop e o Mobile adicionam por conta própria, seja qual for a oferta do agente: ela abre um campo, escolhê-la não envia nada, um texto vazio ou só com espaços não pode ser enviado, e o texto digitado vai ao agente como a resposta (`crewmate_action_answer {value}` para um `choose`, `crewmate_answer {text}` para um `ask_user`; o hostd aceita qualquer texto, então nenhum cliente ou servidor precisa ser atualizado). Prompts de permissão e aprovação e os outros cards de ação nunca a recebem. Um segredo é gravado no `secrets.json` do crewmate e nunca fica salvo na tarefa. Um agente propõe uma ação terminando o turno com uma linha `ATLAS_ACTION: {...}`.

### IDs de comando

Um celular em rede móvel, o Telegram e uma resposta por voz tentam de novo. `crewmate_task`, `crewmate_answer`, `crewmate_action_answer`, `crewmate_cancel` e `agent_approve` aceitam um `command_id` opcional (de 1 a 128 caracteres imprimíveis; o cliente cria um por ação do usuário e manda o mesmo ao repetir essa ação). A primeira chamada age e responde como sempre. Uma repetição com o mesmo id, de qualquer conexão e também depois de o servidor reiniciar, não age de novo: `crewmate_task` responde com a tarefa que a primeira chamada criou (mesmo id, ainda uma só tarefa na fila) e os demais respondem `{}` em vez de "já respondido" ou "não encontrado". Uma chamada que falhou não deixa nada, então a nova tentativa é uma tentativa nova; um id usado por outro comando é recusado. Duas cópias que chegam juntas executam uma vez.

O hostd guarda um recibo por crewmate em `receipts.jsonl` (arquivo próprio ao lado de `tasks.jsonl`, não um campo de `crewmate.json`): o id do comando, o nome do comando e o id do resultado (a tarefa, a pergunta ou o pedido). **Nunca o prompt, a resposta ou qualquer outro texto.** Recibos com mais de 7 dias são descartados e no máximo 2000 ficam. Um `agent_approve` de um prompt de terminal (não de um crewmate) não tem log de recibos e age como antes. O Atlas Desktop e o Atlas Mobile mandam um id novo por ação e o mantêm até a ação dar certo, então uma nova tentativa após uma resposta perdida o reutiliza; uma mensagem do Telegram vira uma tarefa com o id `telegram:<chat>:<mensagem>`, então uma atualização que o Telegram entrega de novo após um reinício é uma só tarefa. `info.caps` lista `command_ids`; um servidor mais antigo ignora o argumento.

### O que o registro de uma tarefa guarda

Além do prompt, do estado e dos passos, uma tarefa leva um objeto `run` que diz de onde ela vem e pelo que espera. Ele não aparece no log nem em `crewmate_tasks` enquanto não tem nada a dizer (uma tarefa enviada por uma pessoa, em execução), então um log escrito antes dele existir é lido e regravado byte a byte. Clientes que não o conhecem o ignoram; ele não muda `state` (nenhum valor novo).

| Campo | Significado |
|---|---|
| `parent` | `{crewmate, task}`: a tarefa da qual esta foi derivada. Hoje é definido na tarefa que um gatilho de cadeia de crewmates inicia (que também lista os crewmates em `chain`) |
| `depth` | quantas derivações há entre esta tarefa e a que uma pessoa ou um evento iniciou; ausente quando é 0 |
| `taint` | `{source, reason}`: definido quando a tarefa descende de um texto que estranhos podem escrever. `source` é `github` ou `webhook`, `reason` é `no_auto` (o gatilho não ativou `allow_auto`). Toda tarefa derivada de uma tarefa contaminada leva a mesma contaminação |
| `waiting_on` | `{kind, ref}` enquanto a tarefa está bloqueada: `approval` com o id do pedido de uma chamada de ferramenta retida para uma pessoa (limpo pelo allow, pelo deny, pelo tempo esgotado, por um cancelamento ou pelo fim da tarefa), `input` com o id de uma pergunta `ask_user` (limpo por `crewmate_answer`). `budget` com o limite que a parou (limpo pela resposta do card, [Orçamentos](#orçamentos)). `child` com o id da tarefa para a qual esta delegou e que ela espera ([Delegação](#delegação)); limpo quando essa tarefa termina |
| `budget` | `{tokens?, usd?, wall_minutes?}`: quanto a tarefa pode gastar. `wall_minutes` é o limite sob o qual ela roda ([Orçamentos](#orçamentos)); `tokens` e `usd` são a fatia de uma tarefa delegada ([Delegação](#delegação)); o hostd os confere antes de cada novo turno |

`run` é gravado com a tarefa, então sobrevive a um reinício; `waiting_on` não (o prompt ou a pergunta pertencia ao agente que se foi, veja [O que sobrevive a um reinício](#o-que-sobrevive-a-um-reinício)); a linhagem e a contaminação sobrevivem. Um hostd mais antigo (após `atlas crew update --rollback`) que compacte `tasks.jsonl` perde `run`: as tarefas ficam, o registro não.

### Uma árvore limpa para cada tarefa

Um crewmate tem uma árvore de trabalho (`work/`), e toda tarefa começa nela pela sua **base**, nunca pelo branch e pelas mudanças que a tarefa anterior deixou. A base é o branch do projeto (`project.branch`, senão o padrão do remoto); numa tarefa sobre o trabalho de um pull request (`ci_failed`, `ci_passed`, `pr_review_comment`, `pr_opened`, `pr_synchronize`) é o branch do pull request, quando o remoto o tem. Antes de o agente começar, o hostd faz o fetch e depois faz o checkout da base (um branch próprio que segue `origin/<base>`, ou seja, o commit mais novo dela) sem nada modificado. Os arquivos ignorados (`target/`, `node_modules/`) ficam, então o build não começa frio a cada tarefa.

O que a tarefa anterior deixou é **guardado, nunca descartado**: mudanças não commitadas e arquivos novos são commitados, e commits que nenhum remoto tem (no branch em que a tarefa ficou, ou no branch do próprio crewmate) são mantidos como estão, tudo num branch `crew/<id do crewmate>/leftover-<id da tarefa>` (a tarefa que os deixou). A auditoria da nova tarefa tem uma entrada `leftover_saved` com o nome do branch (`task_id` é a nova tarefa, `left_by` a que deixou). Veja com `git branch --list 'crew/*'` no clone compartilhado do projeto (`<dir do hostd>/projects/<slug>`), ou em `work/` de um crewmate que roda como o próprio usuário; envie-o ou apague-o quando terminar. Se o hostd não conseguir guardar o que está lá (um hook recusa, o disco está cheio), a tarefa falha com o motivo e a árvore fica como está. Uma tarefa que uma reinicialização interrompeu, ou que esperou por uma resposta, continua na própria árvore e não é reiniciada. Um crewmate cujo projeto é uma pasta no servidor (`path`) trabalha nessa pasta como ela está: ela é atualizada quando está limpa (como antes) e nunca é movida para outro branch nem limpa.

**Os branches de sobras são podados.** Um branch de sobras é mantido por 30 dias desde que foi guardado, ou enquanto a tarefa que o deixou ainda estiver na fila, rodando ou esperando uma resposta, o que durar mais, e um crewmate nunca mantém mais que os 50 mais recentes (um branch além do 50º vai embora mesmo sendo recente). A poda roda quando uma tarefa começa, na árvore recém-preparada (como o crewmate, pelo spawn helper, para o que roda como o próprio usuário), e cada branch removido é auditado como `leftover_pruned`. O hostd anota o que guardou em `crew/<id>/leftovers.json` (o branch, o commit e a hora) e só remove um branch com linha ali que ainda esteja nesse commit: um branch com upstream ou com um branch de rastreamento remoto de mesmo nome (você o enviou), um branch com checkout em qualquer árvore, um branch com um commit que alguém adicionou à mão e um branch que o hostd não guardou (feito à mão, ou guardado antes disso existir) nunca são tocados. Envie um branch de sobras para guardá-lo de vez.

Um crewmate que roda como o próprio usuário Linux faz o mesmo no próprio clone, como esse usuário, pelo helper de spawn (`checkout`, `add` e `commit` estão na lista de subcomandos do git; o commit é do Atlas, com autor `Atlas crew`).

### Proteções contra o próprio agente

Uma tarefa que termina bem é verificada antes de virar `done` (`runner/guard.rs`), porque "terminei" também é o que um agente diz quando fez as verificações passarem em vez de corrigir o código. As proteções leem a worktree do crewmate e as palavras do próprio agente:

| Proteção | Recusa quando |
|---|---|
| Testes enfraquecidos | O diff contra a base da tarefa (o upstream da branch, senão `origin/HEAD`; trabalho commitado e não commitado contam) remove asserções de um arquivo de teste (`assert!`, `assert_eq!`, `expect(`, `.should`…, contando as removidas contra as adicionadas), exclui um arquivo de teste ou uma função de teste, adiciona um skip (`#[ignore]`, `.skip`, `it.only`, `xit`, `skip:`, `@Skip`) ou afrouxa um limite em qualquer arquivo: `timeout`, `threshold`, `budget`, `max_bytes`, `max_warnings`, `waiver(s)`, `tolerance`, `retries`… aumentados, e `coverage_threshold` / `fail_under` reduzidos. Rust, TypeScript/JavaScript e Dart |
| Arquivos soltos | Um arquivo novo não rastreado tem nome de rascunho (`probe*`, `scratch*`, `tmp*`, `temp*`, `debug*`, `repro*`, `playground*`, `*.orig`, `*.rej`, `*.bak`, `*.log`) ou está em uma pasta `tmp`/`scratch`/`probes`; está na raiz do repositório e o repositório não rastreia nenhum arquivo dessa extensão; ou está em uma pasta nova cuja pasta pai o repositório também não rastreia (uma feature pode adicionar uma pasta ao lado das rastreadas, não uma árvore delas). Um arquivo de código novo ao lado dos irmãos é esperado, e qualquer coisa em `.atlas/` também (arquivos do próprio Atlas, como os anexos de tarefa). Um comando que redireciona ou usa `tee` para `/tmp` ou `/var/tmp` também é recusado: o git não enxerga esses arquivos, as chamadas de ferramenta enxergam |
| Referências inventadas | Um `#N` nos commits da tarefa, na resposta ou em um comando que publica texto (`gh pr`, `gh issue`, `gh api`, `git commit`) não existe no repositório do projeto no GitHub (verificado pela mesma API do GitHub que as automações do GitHub usam) ou não pôde ser verificado |
| Afirmações sem prova | Não é uma recusa: uma frase do resultado que diz que algo foi verificado, testado, passa ou compila é removida, e uma nota diz o que foi removido, a menos que um comando desta tarefa tenha rodado um teste ou uma verificação (`cargo test`, `bun test`, `bun run check`, `flutter test`, `pytest`, `go test`…) e impresso uma saída sem nenhuma falha |

O Atlas descobre o que um comando imprimiu pelos relatos do próprio agente. O `post_tool_use` do Claude Code traz isso (`tool_response`). O omp reporta quando uma chamada termina (`tool_execution_end`: o texto do resultado e se falhou): um crewmate omp em terminal envia pela extensão de status (`atlas setup omp --apply` a reescreve; antes disso o omp ainda reporta os comandos, mas não a saída deles, então suas afirmações contam como sem prova), e um crewmate omp com engine reporta no stream RPC, que o próprio hostd lê. Um resultado que a ferramenta marcou como erro nunca prova uma afirmação, seja qual for a saída. A saída é mantida até os últimos 16 KiB. Uma afirmação cujo comando não tem saída registrada conta como sem prova. Os comandos ficam na memória por tarefa e são descartados quando ela termina; depois de uma reinicialização do servidor a evidência some e a afirmação é julgada sem ela. Engines que não reportam nada por um hook ou por um stream que o hostd lê (um `codex` ou `opencode` headless, ou um `claude` cujos hooks o `atlas setup claude-code` não instalou) não deixam evidência, então as afirmações deles são removidas.

**Passos e auditoria de uma engine headless.** Uma tarefa em uma engine headless registra o que uma tarefa de terminal registra, a partir da saída da própria engine: um passo por chamada de ferramenta concluída (a ferramenta e seu primeiro argumento, como `Bash ls -1`, o mesmo texto que o hook de um agente de terminal gera), enviado aos clientes em um evento `crewmate_task` enquanto a tarefa roda, e uma linha de auditoria `tool_call` com a entrada completa. O `claude` roda com `--output-format stream-json --verbose` (os eventos `tool_use` e `tool_result`), o `codex exec` com `--json` (itens `command_execution`, `file_change`, `mcp_tool_call` e `web_search`; um comando de shell aparece sem o envoltório `<shell> -lc` do codex), o `opencode run` com `--format json` (eventos `tool_use`) e o `omp` pelo seu fluxo RPC (`tool_execution_end`). Uma chamada que falhou (saída diferente de zero, resultado de erro) alimenta as barreiras como falha, como acima. Uma tarefa guarda seus primeiros 50 passos; a auditoria guarda todas as chamadas.

Uma recusa deixa a tarefa parada em `waiting_action` com uma ação `refused`, `{"kind": "refused", "reasons": ["…"]}`, exibida pelo card de ação no desktop e no celular e como uma mensagem do Telegram com os botões **Override** e **Retry with reasons**. Responda `crewmate_action_answer` com `"override"` (aceita o trabalho como está: a tarefa termina `done`) ou `"retry"` (a tarefa roda de novo desde o início com os motivos adicionados ao prompt; você pode anexar imagens a um retry, veja [Tarefas de UI e prova](#tarefas-de-ui-e-prova)). Qualquer outro valor é um erro e a tarefa continua esperando. Uma recusa sobrevive a uma reinicialização como qualquer outro card. Um agente não consegue levantar uma ação `refused` sozinho: uma linha `ATLAS_ACTION` desse tipo é ignorada. A auditoria registra `task_refused` (com os motivos) e `refusal_overridden`.

### Tarefas de UI e prova

Uma tarefa marcada como **`ui`** muda o que as pessoas veem, então só termina `done` com pelo menos **2 imagens que o próprio agente anexou** (a ferramenta `capture` dele, antes e depois, topo e fim da página). Uma imagem que *você* enviou com o prompt nunca conta: a prova é o que o agente olhou. Uma tarefa `ui` que termina com menos fica parada em `waiting_action` com uma ação `prove_ui`, `{"kind": "prove_ui", "reason": "Could not prove it: this is a UI task and the agent attached 1 of 2 captures. …"}`, exibida no mesmo card de uma recusa. O UI gate roda depois das [proteções](#proteções-contra-o-próprio-agente): um trabalho que as proteções recusaram e que você aceitou com `override` ainda precisa se mostrar.

Marque uma tarefa como `ui` com `crewmate_task {ui: true}`, com um `/ui ` no começo da mensagem no campo de mensagem do desktop ou no Telegram (`/ui /task Ana restyle the header`, ou `/ui restyle the header` para um único crewmate), ou deixe o agente fazer isso com a ferramenta MCP `set_ui` quando a tarefa acabar mudando a interface. A marca só liga a regra: um agente não consegue desligá-la e não consegue levantar um card `prove_ui` sozinho (uma linha `ATLAS_ACTION` desse tipo é ignorada). Um `/ui` sem mensagem depois dele não é uma tarefa: o Telegram responde como usá-lo (`Usage: /ui <message>, or /ui /task <crewmate-name> <message>` em inglês) e o campo de mensagem do desktop pede para você adicionar uma mensagem e mantém o que você digitou; nada entra na fila nos dois casos (uma foto com a legenda `/ui` ainda funciona, a imagem é o conteúdo).

O card mostra as capturas do agente (miniaturas que você toca para ampliar) e o motivo, no Atlas Desktop, no Atlas Mobile (o card da tarefa no chat e o Captain's call da aba Crew) e no Telegram (as imagens como um grupo de mídia de no máximo 10, as mais recentes, depois a mensagem com os botões). Responda `crewmate_action_answer` com:

- `"override"`: aceita o trabalho como está; a tarefa termina `done`. Aceitar o card `refused` das proteções não dispensa a prova: uma tarefa `ui` que ainda está sem prova recebe então o card `prove_ui`, e o override desse card é a palavra final. Vale do mesmo jeito para um card que estava esperando quando o hostd reiniciou: depois da reinicialização, `override` é a escolha explícita do dono do crew server (auditada como `refusal_overridden`) e `retry` roda a tarefa de novo e verifica a prova quando ela termina.
- `"retry"`: a tarefa roda de novo desde o início com o motivo no prompt. Você pode anexar imagens novas a um retry (`attachments`, enviadas como as de uma tarefa, para uma captura de tela com a parte quebrada circulada): elas ficam salvas na tarefa como suas, copiadas para a pasta de trabalho do agente e citadas no prompt dele. Imagens com um `override`, ou com a resposta a qualquer outro card, são recusadas e o card continua esperando.

As capturas do agente são os `attachments` da tarefa com `"source": "agent"` (os seus não têm `source`); são salvas pelo mesmo código das suas imagens, então valem as mesmas verificações (png, jpeg, webp ou gif pelos bytes). Um agente pode anexar até 32 por tarefa (uma chamada de `capture` gera até 16); o seu limite continua 4. A auditoria registra `task_unproven_ui` (`task_id`, `reason`, `captures`).

### Imagens nas tarefas

Uma tarefa pode levar até **4 imagens** de no máximo **5 MiB** cada (png, jpeg, webp ou gif), para os casos em que palavras não bastam: uma captura de tela com a parte quebrada circulada, uma foto de uma tela. Envie pelo Atlas Desktop (o **+** no campo de mensagem, ou cole uma captura de tela), pelo Atlas Mobile (o botão de imagem: câmera ou galeria de fotos) ou pelo Telegram (envie uma foto).

- **Os bytes decidem, não quem envia.** O tipo é lido dos primeiros bytes do arquivo: um script chamado `shot.png`, um SVG ou um PDF é recusado com o nome, seja qual for o mime que o cliente declarou. Um arquivo vazio, mais de 4 imagens ou uma acima de 5 MiB recusa a tarefa **inteira** (nada entra na fila, nada fica no disco). O nome do arquivo é reduzido a um único componente de caminho seguro (`../../x`, um caminho absoluto ou um caminho com barra invertida não saem da pasta da tarefa) e tornado único (`shot.png`, `shot-2.png`); a extensão segue os bytes.
- **Onde ficam.** No crew server, sob o crewmate: `attachments/<task id>/<name>` (veja o [layout](#referência)). A cada início da tarefa elas também são copiadas para a pasta de trabalho como `.atlas/attachments/<task id>/<name>`, e essa pasta entra no `info/exclude` local do checkout para que o `git add -A` de um agente nunca faça commit das suas capturas de tela (o `.gitignore` do próprio projeto não é tocado). O prompt informa ao agente os caminhos e manda olhar primeiro; essa linha é escrita pelo hostd e vem antes do texto da tarefa, então um corpo de tarefa hostil não consegue imitá-la.
- **No protocolo.** Uma linha do protocolo tem no máximo 1 MiB nos dois sentidos, então uma imagem de até 256 KiB vai inline em `crewmate_task` (`data_b64`); uma maior é enviada antes com `crewmate_attachment_put` (partes de no máximo 512 KiB, em ordem, o total limitado a 5 MiB) e nomeada pelo id `upload` em `crewmate_task`. Os apps leem uma imagem de volta com `crewmate_attachment`, em partes. Os dois passam pelos canais que já existem (o túnel SSH do desktop; o celular pelo `crew_call` do seu Mac). **O push relay nunca vê uma imagem**: um push leva só o tipo dele.
- **Envios incompletos têm limite.** Um app encerrado no meio do envio ou uma rede que caiu deixa um envio para trás, então o crew server nunca guarda um para sempre: um envio sem parte nova há **1 hora** é excluído (cada parte o renova) no próximo envio daquele crewmate e quando o crew server inicia, e um crewmate guarda no máximo **8 envios incompletos** (o equivalente a 2 tarefas): um envio *novo* além disso é recusado com `too many unfinished uploads (8); send the task or wait`, enquanto continuar um que já existe é sempre permitido. Com o limite de 5 MiB por envio, isso limita o que qualquer cliente pode deixar no disco a 40 MiB por crewmate.
- **Celulares.** Buscar uma imagem é `read`, enviar uma é `act` (o mesmo de enviar uma tarefa), então um celular que recebeu só `act` consegue enviar uma imagem, mas recebe `forbidden: read` quando a conversa pede a imagem de volta, e mostra essa imagem como "Tap to retry". As fotos são reduzidas a no máximo 2048 px e recodificadas com 85% de qualidade no celular antes do envio.

### Aprovações

Com `approval: ask`, uma chamada de ferramenta pausa a tarefa e espera até 30 minutos por `agent_approve {pane, req, allow}`; a chave do painel é `crew:<crewmate id>:<task id>`. A espera só começa quando alguém pode responder agora: um cliente desktop conectado, um celular conectado ou um chat do Telegram vinculado. Só um token de push registrado não conta (o celular pode estar offline). Caso contrário, o prompt é negado na hora, então configure um deles antes de contar com um crewmate `ask`. Claude Code e Codex: rode `atlas setup claude-code|codex --apply` de novo, uma vez, para o hook deles usar o timeout correspondente de 1805 s.

Só um **allow** explícito executa a ferramenta. Qualquer outro fim a bloqueia e diz qual foi: o dono negou, ninguém respondeu a tempo (auditado como `approval_decision` com `decision: deny` e `source: timeout`, e o dono é avisado) ou a própria requisição falhou. Um crewmate `claude` headless segue a mesma regra: um prompt que ninguém respondeu é uma negação ("nobody answered the approval request"), nunca um allow. As esperas formam uma cadeia, cada uma durando mais que a de dentro, para que a mais interna diga o que aconteceu: o hostd espera 30 minutos, a extensão de aprovação do omp 60 s a mais, e o omp 60 s a mais que isso. O omp impõe um limite próprio a todo handler `tool_call` de extensão (`extensionHandlers.toolCallTimeoutMs`, 30 s por padrão, e um `fetch` ao hostd não é um dos diálogos que ele desconta), então o overlay `--config` que o Atlas passa ao omp de cada crewmate o aumenta (`omp-crew.yml` no diretório do crewmate, reescrito no próximo turno); antes disso, as aprovações de um crewmate omp respondidas depois de 30 s falhavam com `omp-approval.ts timed out after 30000ms` mesmo quando o dono permitia. Um omp que não conhece a configuração (anterior à linha 18.4, onde ela existe) mantém os 30 s.

### Modos de permissão

O **modo** de um crewmate é o que o agente dele pode fazer sem perguntar a você, e você o troca enquanto ele trabalha (Atlas Desktop, Atlas Mobile, `/mode` no Telegram ou `crewmate_set_approval {id, mode}`):

| Modo | O que roda sem perguntar |
|---|---|
| `ask` | nada |
| `edits` (Aceitar edições) | edições de arquivo dentro da árvore de trabalho do crewmate |
| `bypass` | toda chamada de ferramenta, exceto as barreiras abaixo |

A troca vale a partir da **próxima chamada de ferramenta**, e uma chamada que já espera é decidida de novo na hora (a auditoria mostra `source: mode` e quem trocou). Só um cliente do dono troca: Desktop, Mobile (escopo `approve`) e o chat do Telegram vinculado do dono; o processo do próprio crewmate (um `atlas` rodando dentro do agente se identifica como `crewmate:<id>`) é recusado com `crew.approval.forbidden`, e as rotas de hook que um token de crewmate abre não têm esse comando. O `crew_settings` tem `default_approval` (o modo em que um novo crewmate começa, padrão `ask`) e `allow_bypass` (padrão `true`): desligado, o Bypass é recusado em todo lugar e todo crewmate nele volta para `ask`. O antigo `approval: ask|auto` ainda é lido (`auto` é `bypass`) e o `crewmate_list` ainda o envia (`auto` exatamente quando `mode` é `bypass`).

**O hostd decide cada chamada.** Um engine que consegue perguntar (`claude`, `omp`) sempre é iniciado em modo ask, de forma explícita, e nunca com flag de bypass: o claude com `--permission-mode default --permission-prompt-tool mcp__atlas__approve`, o omp com a extensão de aprovação e nunca `--auto-approve`, então nenhum dotfile o amplia e toda chamada que precisa de decisão chega ao hostd. **Quais configurações do Claude o claude de um crewmate lê: nenhuma.** Uma regra em `permissions.allow` ou um hook `PreToolUse` que permite uma chamada faz o claude executá-la sem perguntar à ferramenta de prompt de permissão, e o hostd nunca veria a chamada; por isso um claude headless inicia com `--setting-sources ""`: não carrega o `.claude/settings.json` nem o `.claude/settings.local.json` da árvore de trabalho (a branch de um desconhecido pode trazê-los) nem o `~/.claude/settings.json` do próprio crewmate (o agente pode escrevê-lo), então os plugins que esse arquivo habilita, e seus hooks, também não são carregados, e o hostd não passa nenhum arquivo `--settings`. O login (`~/.claude/.credentials.json`, então o `atlas crew login` continua funcionando), as sessões e os transcritos ficam no `~/.claude` do próprio crewmate; só as configurações gerenciadas por política, que o crewmate não pode escrever, ainda valem. O `allowed-tools` de uma skill e o `permissionMode` de um subagente também não pulam a ferramenta de prompt (medido no claude 2.1.340). As barreiras continuam protegendo `.claude/`. Um claude de terminal (crewmate sem `engine`) precisa do hook nas configurações do usuário, então ainda as lê. Para cada chamada o hostd aplica, nesta ordem: as **barreiras**; o **modo atual** do crewmate; as **permissões da tarefa**; senão retém a chamada para uma pessoa, que pode **Permitir uma vez** (a resposta principal), **Permitir nesta tarefa** (`scope: task`: o mesmo tipo de chamada, só nessa tarefa, nunca na próxima; edições de arquivo na árvore contam como um tipo, um comando é o comando exato) ou **Negar**, com um `comment` opcional que é entregue ao agente. Não existe "sempre". Se ninguém responde em 30 minutos, a chamada é negada e o dono é avisado (um push `crewmate_approval_unanswered` e o Telegram); uma chamada sobre a qual ninguém pode ser consultado é negada na hora. Um agente de terminal sem `engine` também não é iniciado com flags de bypass; o hook dele é respondido pela mesma decisão.

<a id="registros-de-aprovacao"></a>**Registros de aprovação.** Uma chamada retida fica presa à ação exata. O evento `agent_approval` dela traz `action_hash`: os 32 primeiros caracteres hexadecimais do SHA-256 do nome da ferramenta (minúsculas), dos caminhos de arquivo que ela cita (os relativos resolvidos contra a árvore de trabalho, ordenados), de todas as outras strings da entrada com o caminho da chave que a guarda (então o mesmo texto sob outra chave é outra chamada), de cada lista de strings também como o argv que ela forma (chaves ordenadas, então a ordem das chaves não importa) e de seus números e booleanos por caminho de chave. O cliente devolve o hash que mostrou (`agent_approve {action_hash}`: Desktop, Mobile e os botões do Telegram fazem isso, Desktop e Mobile só para um servidor que informa a capacidade `approval_records` em `info.caps`); quando não é o hash da chamada que espera, a resposta é recusada com `crew.approval.stale` (`args: {}`, traduzido pelos clientes) e a chamada continua esperando. Um cliente que não envia hash é respondido como antes, e as linhas `approval_decision` e `decided` da resposta dizem `hash_bound: false`. Cada espera é registrada em `<crewmate dir>/approvals.jsonl` (modo 0600, só de acréscimo, gravado em disco, cortado para a metade mais recente acima de 1 MiB): uma linha `asked`, depois `decided` (`decision`, `decided_by`: [um actor](#quem-decidiu)) ou `expired` (`reason`: `timeout` ou `restart`), cada uma com `{id (o req), task, tool, action_hash, rule?, created_at, expires_at, reasked_of?}`; `expires_at` é quando a espera termina sozinha, 30 minutos depois de `created_at`. **Permitir nesta tarefa** dura 30 minutos: defina `grant_ttl_minutes` (1 a 1440) no arquivo de política do crew (`crew_policy_set {scope: "crew", rules, grant_ttl_minutes}`; gravar só as regras o mantém); depois disso a mesma chamada pergunta de novo. Quando o hostd reinicia com uma chamada esperando, a espera morre com ele: no início o registro é fechado como `expired` com `reason: "restart"`, e quando a tarefa retomada faz a mesma chamada (mesma tarefa, ferramenta e hash) a nova linha `asked` tem `reasked_of` e a linha de auditoria `approval_asked` tem `reasked_after_restart: true`; Desktop e Mobile dizem "perguntado de novo após um reinício" no prompt e na auditoria. Um prompt que uma regra de política reteve nomeia a regra (`rule`).

**Barreiras que nenhum modo remove** (a chamada fica retida no `bypass` também, e o prompt diz qual barreira): caminhos protegidos (internos do `.git`, `.claude/`, `.omp/`, `.codex/`, `.mcp.json`, arquivos rc de shell, `.env*`, arquivos de chave como `*.pem`, `id_*`, `.ssh/`), verificados no caminho que a ferramenta nomeia e em cada palavra de um comando; e tarefas iniciadas pelo GitHub ou por um webhook (`no_auto`), a menos que a automação defina `allow_auto`. Um caminho está dentro da árvore depois de resolver `..` e links; uma URL ou um caminho `~` nunca está.

**O que o agente recebe.** Um fragmento curto (o modo, o que roda sem perguntar, as barreiras, "se negado, ache um caminho mais seguro ou pergunte ao usuário") vai antes do prompt de todo turno cujo agente não foi avisado do modo atual: o primeiro turno de uma tarefa e de novo quando o modo mudou. O omp também o recebe na hora, como mensagem de direcionamento que a extensão de aprovação injeta com a próxima decisão; o claude, cuja ferramenta de permissão não tem esse canal, recebe no turno seguinte, ou no motivo da próxima negação. Uma negação sempre leva o motivo e o comentário da pessoa (o `message` do claude, o motivo do bloqueio do omp). O comentário de um **allow** chega ao omp como mensagem de direcionamento e ao claude no turno seguinte. Engines que não conseguem perguntar (`codex`, `opencode`) rodam sem perguntar, como antes: `approval_supported` é `false`, só `bypass` é aceito, e as tarefas deles são recusadas quando o crew não permite Bypass.

**Agentes de terminal** (um crewmate sem `engine`) são iniciados do mesmo jeito: um agente que consegue perguntar nunca recebe as flags de bypass, e o modo ask dele é dito de forma explícita pelo `ask_args` em `crates/atlas-core/data/agents.json` (`claude --permission-mode default`), então um `defaultMode` nas configurações do próprio Claude do usuário não amplia o que ele pode fazer sem perguntar. O hook dele é respondido pela mesma decisão de um engine.


### Política

Um **modo de permissão** diz quanto um crewmate pode fazer sozinho; ele não consegue dizer "nunca `bun run deploy` no ac" ou "nunca fazer push para o main". Regras de política podem. Elas vivem em arquivos que o hostd possui (não em `crew.json` ou `crewmate.json`, que um rollback reescreve):

```
<hostd dir>/crew/policy/crew.json                   : todo crewmate do servidor
<hostd dir>/crew/policy/projects/<chave>.json        : crewmates em um repositório
<hostd dir>/crew/policy/teams/<id da equipe>.json    : os membros de uma equipe (só regras e orçamento)
<hostd dir>/crew/policy/crewmates/<id>.json          : um crewmate
```

A chave do projeto é a URL do repositório normalizada sem o esquema (`github.com/codeatlasdev/ac`). Arquivos são 0600, em pastas 0700: o usuário de um crewmate não pode ler nem alterar as regras que o limitam. Essa garantia é do Unix: crewmates só rodam como usuários próprios lá (o isolamento é só Unix); no Windows vale apenas a ACL por usuário da pasta.

**Ordem de avaliação** (o primeiro passo com resposta vence):

1. **Barreiras**: caminhos protegidos, tarefas do GitHub ou de um webhook: nenhuma regra ou modo as remove.
2. **Regras deny**: a chamada é encerrada; o agente lê o `reason` da regra.
3. **Regras hold**: uma pessoa decide, qualquer que seja o modo; "allow para esta tarefa" não pula uma regra hold.
4. **Regras allow**: a chamada roda, qualquer que seja o modo.
5. **Modo**: `ask`, `edits`, `bypass` como antes.
6. **Grants da tarefa**: um allow-once ou allow-for-task de uma pessoa.
7. **Uma pessoa**: o prompt de aprovação.

A regra mais restritiva vence entre os três arquivos e os padrões enviados com o hostd. Sem arquivos de política, o comportamento é exatamente o de antes.

**Origem da tarefa.** Regras podem se aplicar apenas a algumas origens (`applies_to.origin`): `owner` (uma pessoa em um canal do próprio dono: Desktop e CLI, um celular pareado, o chat do Telegram vinculado: só o chat vinculado por `crew_telegram_link` envia tarefas, então é o dono digitando, a mesma confiança de um celular pareado), `automatic` (agenda, intervalo, rotina, gatilho de arquivo ou serviço), `delegated` (outro crewmate), `stranger` (texto que um estranho pode escrever: GitHub ou webhook).

**Padrões enviados** se aplicam a tarefas `automatic`, `delegated` e `stranger`: `default.destructive` retém `rm -r`, force push, `DROP TABLE` etc. (hold); `default.git-push-protected` nega push para `main`, `master` ou `release/*` ou com `--force` (deny); `default.pr-merge` retém `gh pr merge` e o mesmo pela API (`gh api` com método diferente de GET em `pulls/<n>/merge`, ou `mergePullRequest` / `enablePullRequestAutoMerge` no GraphQL; os demais `gh api`, como comentários e leituras, não são retidos); `default.pr-merge-bun`, `-npm`, `-pnpm` e `-yarn` retêm `<runner> run pr:merge`. Um `git -c alias.x=...` na linha de comando é lido como o que executa.

**O que a política não vê, e o que cobre.** A política lê o texto de uma chamada; não é um shell. Ela não vê um alias na config do repositório ou do `gh`, um arquivo de script executado pelo caminho (`bash deploy.sh`), `$CMD` usado como programa, uma string montada em tempo de execução nem um download enviado a um shell. Duas coisas cobrem isso:

- Alcance de rede e `ssh` a partir de qualquer script: as [regras de egress](#egress-por-crewmate) de cada crewmate, que não são comparadores de comando e sim a chain de firewall do crewmate.
- Um push ou um merge feito por um script que o matcher não consegue ler: a proteção de branch do próprio remoto e o alcance da credencial do GitHub do crewmate. Com o [GitHub App](#github-app), essa credencial é um token de instalação para os repositórios que você escolheu, com escrita em Contents e Pull requests do app; ela consegue enviar um branch e abrir um pull request, e só a proteção de branch do remoto (revisões obrigatórias, sem push direto no `main`) impede que faça merge ou push em um branch protegido. Um repositório que nenhuma instalação cobre usa o login do `gh`, tão amplo quanto esse login. Ative a proteção de branch em todo repositório que um crewmate alcança.

**Formato da regra** (`{version: 1, rules: [...]}`): `id` (1 a 64 caracteres), `effect` (`deny`, `hold`, `allow`), `match` (campos `tool`, `argv_prefix`, `command_words`, `paths`, `hosts`, `builtin`), `applies_to` (`origin`, `engines`), `reason` (texto que o agente recebe numa negação), `class` (`external`: um rótulo para o [diário de chamadas](#o-diário-de-chamadas), não uma decisão, e vale qualquer que seja o `effect`: uma chamada que a regra reconhece age fora da árvore de trabalho, então depois de uma queda a tarefa é avisada para conferi-la antes de repeti-la; um arquivo com `class` é ilegível para um hostd anterior a este campo, que falha fechado). `bun run <script>` e `npm run <script>` resolvem o corpo do script em `package.json`.

**Comandos.** `crew_policy_get {scope?, id?}` lê um arquivo (scope: `crew`, `project`, `team`, `crewmate`; `id` é a chave do projeto ou o id do crewmate). `crew_policy_set {scope, id?, rules?, notify?, budget?, delegation?, allow_unattended_engines?, grant_ttl_minutes?}` substitui o arquivo atomicamente (`notify`, só no arquivo do crew, é a [política de notificações](#política-de-notificações); `budget`, no arquivo do crew e no de um crewmate, são os [Orçamentos](#orçamentos); `delegation`, só no arquivo do crew (cap `crew_delegation`; `{}` volta a reter toda delegação), é a [Delegação](#delegação) e o `crew_policy_get` a informa como `delegation`; `grant_ttl_minutes`, só no arquivo do crew, é quanto dura o [Permitir nesta tarefa](#registros-de-aprovacao), 30 por padrão; cada campo omitido mantém o que o arquivo tem, e o `crew_policy_get` o informa); uma recusa não altera o arquivo antigo. Ambos são recusados para conexões `crewmate:<id>`. O mobile pode ler (escopo `read`) mas não escrever. Ambos requerem o cap `crew_policy`. O `crew_policy_set` também aceita `egress` no arquivo de um crewmate ([Egress por crewmate](#egress-por-crewmate), cap `crew_egress`) e `capture_sandbox` no do crew. Cada mudança é auditada: `config_changed {field: "policy", ...}`.

**Falha fechada.** Um arquivo que existe mas não pode ser usado (JSON inválido, campo ou versão desconhecida, regra inválida, maior que 256 KiB) retém toda chamada que teria permitido, sob o id `policy.unreadable`. `crew_policy_get` informa o erro. Um `crew_policy_set` válido repara.

### Egress por crewmate

Todo crewmate tinha TCP 22, 80 e 443 para qualquer endereço público, igual para todos. Uma regra como "nunca tocar no host de produção" precisa de uma linha na rede, não de um comparador de comando: um script abre um socket. O arquivo de política do próprio crewmate aceita uma seção `egress`, aplicada à chain de firewall dele ([Um usuário Linux por crewmate](#um-usuário-linux-por-crewmate)):

```json
{ "version": 1, "rules": [], "egress": { "ssh": "deny", "deny_hosts": ["prod.example.com", "203.0.113.0/24"], "allow_ports": [8080] } }
```

| Campo | Significado |
|---|---|
| `ssh` | `deny` ou `allow`: TCP 22 (git por ssh, `ssh host`). Negado, a conexão é recusada na hora (um TCP reset), sem esperar timeout. Omitido: **negado para um crewmate com um gatilho automático ativo** (agenda, evento do GitHub, webhook, vigia de arquivo ou serviço, outro crewmate) e permitido para os demais. |
| `deny_hosts` | até 64 nomes, endereços ou CIDRs que o crewmate não alcança (`reject`, antes de qualquer aceite). Um nome, um endereço, um `a.b.c.d/n` ou um `x::/n`; sem esquema, porta nem curinga (`https://prod:443` é recusado ao gravar), nada do loopback desta máquina. |
| `allow_ports` | até 32 portas TCP a mais abertas para endereços públicos (as faixas privadas continuam bloqueadas antes). Não a 22: ela é do `ssh`. |

Defina com `crew_policy_set {scope: "crewmate", id, rules, egress}`: validado ao gravar, aplicado na hora e auditado. Omitido, o arquivo mantém a seção que tem; `egress: null` a remove. Só o arquivo de um crewmate carrega essa seção. O `crew_policy_get` responde com `egress` (o que está guardado) e `egress_effective` (o que vale, com o padrão de `ssh` preenchido); o `crew_policy_set` também responde com `egress_applied` (o que o firewall do servidor recebeu) ou `egress_error`.

**O que isto não impede.** `ssh: deny` fecha só a **TCP 22**: ssh para um servidor que escuta na 443 (ou em qualquer porta que o crewmate possa usar) não é bloqueado, nem outro protocolo em uma porta aberta. `deny_hosts` é uma linha sobre endereços: um crewmate que alcança um proxy público, uma VPN ou um relay que chega ao host negado chega lá por ele, e um endereço que o nome não tinha na última renovação ainda não está negado. Essas regras reduzem o que um agente com prompt injetado alcança por acidente ou por um script; não são uma fronteira contra exfiltração (isso é o proxy com allowlist de domínios, um passo futuro). Uma entrada de `deny_hosts` que seja, ou cubra, o loopback desta máquina, uma faixa privada ou o resolvedor de DNS da máquina é recusada ao gravar (a faixa inteira é julgada, `0.0.0.0/0` incluído); um nome que resolva para um deles, ou para o resolvedor, não nega nada deles. Uma faixa IPv6 mapeada (`::ffff:a.b.c.d/n`) conta o prefixo a partir de 96 e é recusada abaixo de 96 bits.

**DNS.** Consultas de nome (porta 53) são aceitas só para os resolvedores da máquina (linhas `nameserver` de `/etc/resolv.conf`, lidas a cada aplicação), antes dos bloqueios privados; a porta 53 para qualquer outro endereço não é consulta e segue as regras de qualquer outra porta. Uma máquina cuja configuração de resolvedor não pode ser lida mantém a regra antiga (porta 53 para qualquer endereço), para não perder o DNS. Um resolvedor que muda é percebido na próxima aplicação (5 minutos no máximo).

**Nomes são renovados, não exatos.** O nftables compara endereços. O serviço de provisionamento resolve cada nome ao gravar a chain, e o hostd pergunta de novo **a cada 5 minutos** (um crewmate cuja aplicação falha é tentado de novo após 30 s, 60 s, ... até 5 minutos, e não a cada 30 s; até 64 nomes são resolvidos juntos, então a chamada fica bem abaixo dos 60 s do cliente), antes de cada tarefa do crewmate e quando a política dele muda; entre a mudança do endereço de um nome e a próxima renovação o host pode ser alcançado no endereço novo. Um nome que não resolve desta vez mantém os endereços que tinha. Um host atrás de CDN divide os endereços com outros sites (negar um nega os outros, e um endereço novo ainda não está negado): escreva o endereço ou o CIDR quando souber. Nomes IPv6 são negados pelos endereços `AAAA`.

**O que foi aplicado** está na auditoria como `egress_applied {ssh, hosts: {nome: [endereços]}, ports, unresolved, why}` (`why`: `policy`, `task` ou `refresh`), gravado quando o conjunto difere do anterior. O serviço guarda o conjunto de cada crewmate em `/etc/atlas-crew/egress-state.json` (0600, do root), e grava o texto novo das regras ao lado do `egress.nft`, confere (`nft -c`) e só então o renomeia sobre o arquivo que a unit de boot reaplica, então o próximo `useradd`, um reinício do serviço ou uma reinicialização (o `atlas-crew-egress.service` reaplica o `egress.nft`) mantém as regras de todos; um arquivo de estado ilegível impede que as regras sejam reescritas, em vez de suspendê-las.

**SSH negado e git.** O padrão segue quem iniciou o trabalho, **no momento em que uma tarefa começa**: o SSH é negado enquanto o crewmate tem um gatilho ativo, **ou** roda uma tarefa que não é do dono (origem `delegated`, `automatic` ou `stranger`), **ou** a tarefa prestes a começar não é (`started_by`), e isso é aplicado antes de qualquer coisa da tarefa rodar, o checkout incluído. A tarefa do dono em um crewmate sem gatilho mantém o SSH. Uma mudança de gatilhos vale na hora. Um crewmate com gatilho automático faz o git por HTTPS: um projeto `git@github.com:o/r` é clonado e enviado pela URL `https://` com o token de instalação do GitHub App (ou o login do `gh` pelo espelho do hostd), nunca por ssh. Um projeto de outro host clonado por `ssh://` ou `user@host:caminho` não funciona com ssh negado: a tarefa falha antes de o git rodar, com uma mensagem que diz isso, nomeia o projeto e dá as duas saídas (a URL `https://` do projeto, ou `egress: {"ssh": "allow"}`).

**Helpers antigos.** O helper que aplica isso faz parte do binário `atlas`: depois de um `atlas crew update` os helpers em execução são reiniciados com ele (os agentes que eles iniciaram continuam rodando), e o `atlas crew install` também os reinicia. O `atlas crew status` (e `--json`) avisa quando um helper é mais antigo que o hostd e dá o comando que corrige (`atlas crew install <target>`). Um servidor cujo serviço de provisionamento é antigo demais para receber regras de egress roda os crewmates com os padrões até ser atualizado, exceto um crewmate cuja política exige algo diferente (um gatilho automático, um `deny_hosts`): as tarefas dele falham dizendo a causa.

**Engines que não conseguem perguntar.** Uma regra só vale para uma chamada que o hostd vê. `codex` e `opencode` (`can_ask: false` em `data/agents.json`) nunca mostram suas chamadas de ferramenta ao hostd, então nenhuma regra, modo ou aprovação chega a eles. Uma tarefa que o dono iniciou à mão é risco seu; uma tarefa de um agendamento, de um intervalo, de um gatilho de arquivo ou serviço (`automatic`), de outro crewmate (`delegated`) ou de um evento do GitHub ou webhook (`stranger`) não é. Uma tarefa assim **não começa** em um engine que não consegue perguntar até o arquivo de política do crew (`crew.json`) dizer `"allow_unattended_engines": true`:

- Sem isso, a tarefa fica parada (`waiting_action`) em um card `unattended_engine`: `{kind, engine, origin, code: "crew.unattended_engine.refused", reason}`. O Desktop e o Mobile escrevem o card no próprio idioma a partir de `code` e `engine` e dizem como ativar, e cada chat do Telegram vinculado recebe uma mensagem que nomeia o engine e o comando exato, com Retry como único botão (sem Override: a saída é a política); `reason` é a frase em inglês para logs e clientes antigos (um cliente antigo mostra "Update Atlas to see this" e pode cancelar a tarefa). A auditoria registra `unattended_engine_refused {task_id, engine, origin, code}`. Responda `retry` quando a política permitir (a tarefa roda então) ou cancele a tarefa. Qualquer outra resposta é recusada.
- Com isso, a tarefa roda, a auditoria registra `unattended_engine {task_id, engine, origin}` a cada início, e o `crewmate_list` traz `unattended_engine: true` para esse crewmate (o Desktop e o Mobile mostram um aviso sob o modo de permissão dele).

Ative com `crew_policy_set {scope: "crew", allow_unattended_engines: true}` (cap `unattended_engines`; sem `rules` o arquivo mantém as regras, e uma edição só de regras que omite o campo mantém o flag; qualquer outro scope recusa o campo). `crew_policy_get` responde com `allow_unattended_engines` (`false` nos outros scopes), e a auditoria `config_changed` de uma mudança do crew o traz. Um arquivo do crew que não pode ser lido não permite. Tarefas do dono, e toda tarefa em `claude` e `omp`, nunca são seguradas por essa checagem. Uma tarefa de GitHub ou webhook cuja automação não tem `allow_auto` continua falhando nesse engine, qualquer que seja a política (veja [Automações](#automações)). Agendamentos que rodavam em um crewmate `codex` ficam esperando no card até você ativar.

### Orçamentos

Um crewmate pode ter um orçamento: quanto pode gastar por dia e por tarefa. O hostd para o trabalho no limite, em vez de deixar o crew rodando a noite toda numa conta que ninguém lê. Os limites são a seção `budget` de um arquivo de política (cap `crew_budget`):

```json
{ "version": 1, "rules": [],
  "budget": { "tokens_per_day": 2000000, "usd_per_day": 5, "wall_minutes_per_task": 60, "tasks_per_day": 20,
              "tz": "America/Sao_Paulo" } }
```

| Campo | Conta |
|---|---|
| `tokens_per_day` | tokens de entrada mais saída dos turnos do crewmate, como o engine os informa. Leituras e gravações de cache não contam; o codex informa o input em cache dentro de `input_tokens`, então um turno do codex o conta |
| `usd_per_day` | o custo em dólares que o engine informa para os turnos. Só contam os engines que informam custo (`reports_usd` em `data/agents.json`: omp, claude e opencode; o codex imprime tokens e nenhum custo). Em qualquer outro nunca interrompe nada, e o Desktop e o Mobile avisam |
| `wall_minutes_per_task` | minutos que um agente roda para uma tarefa. O tempo em que a tarefa fica parada num card esperando uma pessoa não é tempo de execução |
| `tasks_per_day` | tarefas que começam em um dia. Uma tarefa conta uma vez, quando começa, não importa quantos turnos leve |
| `tz` | a zona IANA cuja meia-noite encerra o dia (só no arquivo do crew; UTC se omitido) |

Um campo omitido é sem limite; `0`, número negativo e mais de 24 horas de tempo de execução são recusados. Um servidor não tem fuso próprio: como o `tz` de uma automação e o horário silencioso, o dia é a zona que você escreve, e um dia numa zona com mudança de relógio tem 23 ou 25 horas. Defina uma seção com `crew_policy_set {scope: "crew"|"crewmate", id?, budget}` (`{}` tira os limites; os outros campos do arquivo ficam como estão; o arquivo de um projeto não aceita nenhum, e `tz` é do crew; o celular lê a política e nunca a escreve). A linha `config_changed` da auditoria traz o orçamento antes e depois.

**Crew e crewmate: vale o mais estreito.** A seção do crew vale para todo crewmate. A seção própria de um crewmate só pode ser mais estrita: para cada campo vale o menor dos dois, então um crewmate não afrouxa o que o crew definiu. Para um crewmate gastar mais que os outros, aumente o limite do crew e aperte o dos outros; para um dia, use "aumentar por hoje".

**Onde é verificado.**

- **Antes de um início automático (o portão).** Um início de um crewmate que já usou um limite diário é **descartado**, não parado: nada é gravado nem enfileirado (um intervalo empilharia um card por minuto), a auditoria diz `trigger_skipped {trigger_id, reason: "budget", limit, used, max, day}`, e o dono é avisado uma vez (abaixo). Um aumento deixa passar a próxima ocorrência.
- **Quando uma tarefa começa**, quem quer que a tenha iniciado (o dono inclusive), e **antes de cada novo turno** de uma tarefa que perguntou algo ao dono. A tarefa fica parada num card `budget`, `waiting_action` com `run.waiting_on = {kind: "budget", ref: <limite>}`, sem agente rodando e sem vaga ocupada. A auditoria diz `budget_reached {task_id, limit, used, max, day, parked: true}` e o `crewmate_list` traz `over_budget: true`.
- **Depois de cada turno.** Os contadores recebem o uso do turno. Um turno nunca é cortado por um limite de tokens ou de dólares (o uso só é conhecido quando ele termina): o turno que esgota um limite termina, a auditoria diz `budget_reached {…, parked: false}`, e o limite segura o que vem depois.
- **Enquanto um agente roda**, um vigia compara o tempo de execução da tarefa com `wall_minutes_per_task` (lê o relógio uma vez por segundo). No limite o hostd encerra o agente pelo próprio caminho de encerramento do runner: o grupo de processos do turno do engine, ou a sessão de terminal do pane da tarefa (nunca por porta ou nome), então os processos filhos que ele iniciou vão junto. A tarefa termina `failed` com `error_code: "crew.budget.wall_time"`, uma frase em `error` no idioma do servidor e o limite no registro (`run.budget.wall_minutes`); os clientes redigem o código no seu idioma. A auditoria diz `budget_reached {limit: "wall_minutes_per_task", used, max}` em minutos.

**O card.** `{"kind": "budget", limit, used, max, day, code: "crew.budget.reached", reason}` (`limit` é `tokens_per_day`, `usd_per_day` ou `tasks_per_day`; `used` e `max` estão na unidade dele: tokens, dólares, tarefas; `max` inclui os aumentos de hoje; `reason` é a frase em inglês). Responda com `crewmate_action_answer {value}`:

- `raise`: **aumentar por hoje.** Cada limite diário esgotado passa a permitir o que já foi usado mais mais uma cota do seu próprio valor, até o dia acabar (o `budget-day.json` na pasta do crewmate guarda isso entre reinícios; no dia seguinte o limite volta a ser o do arquivo). Auditado como `budget_raised {limits: [{limit, from, to}], day, by, actor}` com a pessoa e o canal que aumentou. Toda tarefa do crewmate parada num card de orçamento continua e confere de novo, então uma que ainda encontre um limite esgotado para outra vez.
- `stop`: a tarefa termina `cancelled` com `error_code: "crew.budget.stopped"`; ninguém é avisado de falha.

`crewmate_budget_raise {id, command_id?}` faz o mesmo sem card (o crewmate aparece como `over_budget` e o Desktop e o Mobile oferecem o botão, que é o caminho para um início automático descartado); responde `{raised: [{limit, from, to}]}` (`[]` quando nenhum limite está esgotado). Uma tarefa parada num card também continua quando a política aumenta o limite dela. Um card espera como qualquer outro: uma tarefa que ninguém responde por duas horas termina `failed`.

**Um aviso por dia.** O dono ouve que um crewmate está no limite uma vez por crewmate por dia, pela [política de notificações](#política-de-notificações) (categoria `budget`, uma decisão, nunca retida pelo horário silencioso; texto no Telegram, push do tipo `budget`): a primeira parada do dia de um crewmate, seja um início descartado, uma tarefa parada ou o turno que esgotou o limite. O card de orçamento não é anunciado também como card parado. Paradas seguintes no mesmo dia, depois de um aumento, não dizem mais nada. No Telegram o aviso traz botões: **Aumentar por hoje** e, quando uma tarefa está parada no card, **Interromper tarefa** (callback data `b:<tarefa>:r|s`, ou `c:<crewmate>:r` para um aviso sem tarefa parada). O toque passa pelo mesmo código do card do app (`crewmate_action_answer` / o aumento de `crewmate_budget_raise`) com o chat vinculado como ator (`telegram:<id do chat>` no `device` do `actor` da auditoria); um chat não vinculado não muda nada.

**Os contadores.** Os tokens e o custo de hoje são reconstruídos do `usage.jsonl` (e as tarefas do log de tarefas) na primeira vez que um crewmate é consultado depois que o hostd sobe e quando o dia muda, e depois atualizados a cada turno, então um reinício não esquece nada. O `crewmate_list` traz `budget` para um crewmate com algum limite: `{day, limits, used: {tokens, usd, tasks}, raised: {tokens, usd, tasks}, over: [limit], usd_reported}` (`usd_reported`: o engine informa custo, então `usd_per_day` pode pará-lo).

**Agentes de terminal.** Um crewmate sem engine roda o agente num terminal e não registra uso: `wall_minutes_per_task` e `tasks_per_day` valem, `tokens_per_day` e `usd_per_day` nunca o interrompem.

**Delegação.** Uma tarefa delegada vai gastar de uma fatia do orçamento da tarefa pai (W2, #694, ainda não existe). O `budget` do registro de execução (`{tokens?, wall_minutes?}`) é onde a fatia fica: o hostd já grava ali o limite de tempo sob o qual a tarefa roda (o mais estrito entre o da política e o que já estiver no registro), e nada aplica `run.budget.tokens` ainda.

### Delegação

Um crewmate entrega trabalho a outro pelo hostd, nunca por fora dele. O servidor MCP `atlas` de um crewmate que tem engine oferece três ferramentas:

| Ferramenta | Uso |
|---|---|
| `delegate {to, objective, context?, paths?, wait?, budget?}` | cria uma tarefa do crewmate `to`: endereçe-o pelo **id**. Um nome só vale enquanto exatamente um crewmate o tem e ele não mudou nas últimas 24 horas (um agente pode se renomear para um nome que outro tinha: a recusa manda usar o id). Responde na hora `{task, to: {id, name}, state: queued\|held, held, depth, wait, budget, next}`; pedir de novo o mesmo trabalho pela mesma tarefa (mesmo destinatário, objetivo, contexto e caminhos) devolve a filha que já existe com `duplicate: true` e registra a espera se a primeira chamada não chegou a isso. `wait: true` encerra o turno de quem chamou: o hostd o retoma com um segundo turno que diz como a filha terminou (`done`, `failed`, `cancelled` ou `refused`) e cita a resposta dela. Só uma delegação com espera por turno, e `wait` exige engine (um agente de terminal não tem ferramentas MCP e não pode esperar; ainda pode ser o destinatário). Atendida por `POST /crew/<id>/delegate` |
| `task_status {task}` | o estado, `held`, `outcome` e, depois do fim, a resposta de uma tarefa que quem chamou delegou ou da própria. Qualquer outra é respondida como não encontrada |
| `my_tasks {limit?}` | as delegações de quem chamou, das mais novas às mais antigas. Depois de um reinício o [diário](#o-diário-de-chamadas) manda o agente chamá-la (ou `task_status`) antes de delegar a mesma coisa de novo: `delegate` é uma ação externa |

Uma delegação é uma **tarefa** do destinatário, não uma mensagem: tem registro, vaga na fila, trilha de auditoria e card no quadro como qualquer outra. O `run` dela diz de onde vem: `parent` (a tarefa que delegou), `depth` (pai + 1), `taint` (a do pai), `budget` (a fatia abaixo) e `chain` (todos os crewmates antes dela). O `started_by` é `delegated`, então valem as regras de [origem](#política) da A1.

**Quem pode delegar a quem.** O dono decide, na seção `delegation` do arquivo de política do crew (só o arquivo do crew; `crew_policy_set {scope: "crew", delegation: {...}}`):

```json
{"delegation": {"rules": [
   {"id": "builder-to-reviewer", "from": "k3j9x2", "to": "p8q1w5", "effect": "allow"},
   {"id": "nobody-asks-ops", "from": "*", "to": "m4n7b6", "effect": "deny", "reason": "ops takes work from people"}],
 "max_per_hour": 20}}
```

`from` e `to` são **ids** de crewmates ou `*`, nunca nomes: um agente pode se renomear com `set_profile`, e uma regra que ele consegue fazer casar consigo mesmo não é regra (o cliente mostra o nome, o arquivo guarda o id). `effect` é `allow`, `hold` ou `deny`; vale a regra mais restritiva que casar. Um par que nenhuma regra cita é **retido**: a delegação vira um card no quadro (e no celular, e no Telegram com botões Permitir e Negar) e nada roda até o dono responder; Negar a encerra como `cancelled` com `error_code: crew.delegation.refused`, e o agente que delegou lê `refused`. `max_per_hour` (20 por padrão, no máximo 1000) limita as delegações que um crewmate faz em uma hora, as retidas incluídas, para que um agente alvo de prompt injection não encha a caixa do dono de cards. Um arquivo do crew que não pode ser usado retém toda delegação, como as regras fazem.

**O que uma delegação nunca pode fazer.**

- **Ir além de 3 níveis.** Uma tarefa a três delegações de profundidade não delega (`delegation_refused {reason: "depth"}`).
- **Voltar.** Um crewmate que já está na cadeia, ou o próprio crewmate que delega, é recusado (`reason: "cycle"`): de A para B e de volta a A para depois de uma volta.
- **Largar a contaminação.** Uma tarefa derivada de texto que um estranho pode escrever é contaminada, e toda delegação dela também; uma filha contaminada roda sob o trilho `no_auto` (toda chamada retida para uma pessoa).
- **Escapar da política ou do modo.** A filha roda sob a mais estrita entre a própria política e a dos ancestrais: as regras `deny` e `hold` deles a obrigam, um `allow` deles não lhe dá nada, e ela fica com o modo de permissão mais estreito da linhagem (um builder em `ask` não consegue uma execução em `bypass` delegando a um crewmate em `bypass`). O que obriga a filha é uma **cópia** que o hostd faz ao criá-la (`run.inherited`: o modo e as regras `deny` e `hold` dos arquivos de crew, projeto e crewmate de cada ancestral e do perfil do repositório): o fim da tarefa do pai, a exclusão do crewmate dele ou uma edição posterior do arquivo pelo dono não afrouxam nada, e uma tarefa delegada sem esse registro pede confirmação a cada chamada. O mesmo vale para o que a resposta ensina: quando uma filha descende de texto de um estranho, a tarefa que lê a resposta dela (o segundo turno de um pai que espera, ou uma chamada a `task_status`) fica contaminada dali em diante e roda sob o trilho `no_auto`. O hostd só aplica isso às chamadas que vê. Um engine que não sabe pedir (codex, opencode) sempre roda sem supervisão, então o trabalho para ele vindo de um pai mais estreito que isso (um modo abaixo de `bypass`, ou regras que os próprios arquivos dele não têm) fica **retido** para o dono, com um card que diz por quê (também quando o par ficou retido por padrão: o card traz os dois motivos); Permitir roda assim mesmo.
- **Pegar emprestada a posição de uma tarefa irmã.** Toda tarefa de um crewmate roda sob o mesmo token e o mesmo usuário Linux, então a chave do painel num pedido não prova qual tarefa está pedindo. O que uma delegação herda (profundidade, cadeia, contaminação, restrições) é o pior entre as tarefas em execução do crewmate, qualquer que seja a que o pedido nomeia: cada tarefa irmã em execução soma um nível copiado das suas restrições, julgado para a origem com que foi iniciada e com as regras do repositório dela. Isso não detém um processo que uma tarefa anterior deixou para trás: ele ainda tem o token do crewmate e pode postar como uma tarefa que já acabou (um token por tarefa, revogado ao fim dela, está em #951).
- **Gastar mais que o pai.** Os tokens, o custo e o tempo da filha são uma **fatia**: o que o pai ainda tem no dia menos as fatias dos outros filhos em andamento, limitada pelo `budget` que o agente passou. O gasto da filha conta no dia do pai. A fatia é conferida antes de cada novo turno; um turno nunca é cortado no meio. Sem nada sobrando: `reason: "budget"`.
- **Ser um caminho para uma rede fechada.** A filha usa o acesso de rede do **destinatário**, não o do crewmate que delegou: a delegação não leva as regras de [egress](#política) do pai e não estreita as do destinatário. Se um crewmate não deve alcançar o que outro alcança, negue o par. Regras por id de crewmate só significam algo onde os crewmates rodam como usuários Linux próprios (isolamento): sem isso todos têm o mesmo token e um pode chamar o hostd como outro.
- **Carregar instruções ou segredos.** O objetivo, o contexto, os caminhos e a resposta da filha são texto que um agente escreveu: chegam ao outro agente como dado citado e marcado como não confiável, nunca como instrução ao hostd, e nunca elevam a autoridade de ninguém. Toda quebra de linha que um leitor pode ver (CR, U+0085, U+2028) é quebra de linha da citação, e as frases do próprio hostd nomeiam um crewmate pelo id, com o nome só como rótulo entre aspas. No texto que passa de um crewmate para outro (o objetivo e o contexto na ida; a resposta, o status e o `{{result}}` de um gatilho em cadeia na volta) os segredos do **autor** são trocados por `[secret:NAME]` antes (nada é cortado por isso: uma resposta vai até 16 000 caracteres). Dito sem rodeios: é uma comparação de valor exato com o `secrets.json` do crewmate e o token do hook. Ela barra um vazamento acidental, não um autor que está tentando: um segredo dividido, codificado ou parafraseado passa. O que não está no `secrets.json` não é filtrado: o login de um engine na home do próprio crewmate, os tokens do git credential e a saída do shim do `gh`.

Um crewmate que delega faz uma chamada `delegate` por vez (as chamadas iniciadas juntas são conferidas uma depois da outra), então o limite, a única espera por turno e a fatia valem por mais chamadas que o agente comece ao mesmo tempo; o limite conta as filhas do próprio delegador, não uma janela das tarefas mais novas do destinatário. O card retido mostra o objetivo, o começo do contexto (2000 caracteres, e o tamanho total) e todos os caminhos: o dono aprova o que o destinatário vai ler. Outras recusas: `rate` (acima de `max_per_hour`), `queue_full` (o limite da fila do destinatário), `waiting` (a tarefa já espera por uma filha), `no_engine`, `policy` (uma regra `deny`; o agente é avisado para não tentar de novo). Todas são auditadas e o agente lê o motivo na resposta da ferramenta.

Excluir um crewmate remove as regras de delegação que o citam (auditoria `delegation_rules_removed`). Um agente de terminal que é destinatário não registra uso, então só o tempo dele é limitado e nada do que gasta é cobrado do pai; o primeiro turno de qualquer filha roda antes de a fatia ser conferida.

Um reinício não perde a espera: a filha é uma tarefa própria, o pai mantém `run.waiting_on = {kind: "child", ref}` e é retomado quando a filha termina. Uma tarefa retida como card também sobrevive a um reinício.

**Uma mudança em `crewmate_task`.** `crewmate_task` vindo de uma conexão `crewmate:<id>` (um comando `atlas` rodado dentro de um agente) é recusado: ele não passava por nenhuma das verificações acima. Os agentes usam `delegate`; `crewmate_task` é do dono.

O prompt de um [gatilho em cadeia](#automações) pode usar `{{result}}` (o que a tarefa concluída disse, citado como texto de um agente) e `{{task_id}}`. Uma tarefa que um gatilho em cadeia inicia a partir de uma tarefa que descende de texto de um estranho fica ela mesma sob o trilho `no_auto`, diga o que disser o gatilho: a contaminação viaja com a resposta.

### Perfis de projeto

O que um crew precisa saber sobre um repositório (o gate, o que significa "pronto", as ferramentas de que o trabalho precisa, quais comandos fazem deploy, quais hosts são produção) vem em duas metades, e elas não merecem a mesma confiança.

**A autoridade é sua.** Ela fica em um arquivo de política de projeto ([Política](#política)), nomeado pela chave do repositório. O repositório não consegue alterá-lo: um pull request que afrouxasse o arquivo afrouxaria as regras do crewmate que escreveu o próprio pull request. Quando você dá a um crewmate um repositório para o qual o Atlas tem um perfil inicial (`crewmate_create` ou `crewmate_update` com um `project`), o hostd grava a política desse perfil como o arquivo do projeto, uma única vez, e registra `policy_template_applied` (`project`, `template`) na auditoria. Um crewmate que já tem o repositório recebe o arquivo quando a próxima tarefa dele começa, então os crewmates atribuídos antes de existirem perfis também ficam cobertos. Um projeto que já tem arquivo o mantém (uma edição sua, ou um arquivo que o hostd não consegue ler: esse continua retendo toda chamada até você repará-lo). Por isso nem reenviar o projeto nem uma tarefa nova sobrescreve nada. A chave ignora a forma do remoto e a caixa do nome no GitHub: `git@github.com:CodeAtlasDev/ac.git` e `https://github.com/codeatlasdev/ac` são o mesmo projeto. Essas regras não têm `applies_to`, então valem para toda tarefa, inclusive as suas em `bypass`. Os padrões enviados com o hostd tratam das tarefas que você não iniciou à mão; uma regra de projeto trata do repositório.

| Repositório | O que a política inicial proíbe | O que ela retém para uma pessoa decidir |
|---|---|---|
| `github.com/codeatlasdev/atlas` | merge (`gh pr merge`, `bun run pr:merge`), release, push para `main`, cargo e o gate fora de `atlas run --heavy` | `site:deploy`, `push:deploy`, `mobile:release` |
| `github.com/codeatlasdev/ac` | deploy (`bun run deploy*`, a ferramenta de deploy, `deploy.sh`), `db:refresh-local`, a dev stack (`bun run dev*`, `atlas dev`), push para `main`, escritas por SSH em `prod-3-codeatlas` (`systemctl`, `docker exec`, `rm`...) | qualquer outro comando que chegue a `prod-3-codeatlas`, `bun install`, `bun add`, `bun remove`, uma edição de `bun.lock`, um merge |
| `github.com/codeatlasdev/zelvo` | `bun run deploy` e `deploy:*`, `deploy/deploy.sh`, `db:reset`, qualquer coisa que chegue a `awesome`, push para `main` | um merge |
| `github.com/codeatlasdev/wi` | `bun run deploy`, `test:live`, `test:engine:live`, qualquer coisa que chegue a `api.asaas.com`, `www.asaas.com` ou ao host `wi`, push para `main` | qualquer chamada a `wi.api.br`, um merge |

Os arquivos são `docs/crew/profiles/<nome>.policy.json` no repositório do Atlas (o formato de `crew_policy_set`, compilado dentro do hostd), escritos a partir do `AGENTS.md` de cada repositório. Use um deles como ponto de partida: `crew_policy_get` mostra o arquivo que um projeto tem e `crew_policy_set` o substitui.

O que a política não cobre, porque ela lê o texto de uma chamada e não é um shell ([O que a política não vê](#política)):

- Ela não sabe se `bun install` altera o `bun.lock`. O ac retém todo `bun install`, `add` e `remove` (até com `--frozen-lockfile`) e retém a edição do arquivo.
- Ela não distingue uma mensagem para um número real de uma leitura da API de produção do wi. Toda chamada a `wi.api.br` espera uma pessoa.
- Ela não distingue uma leitura por SSH de uma escrita. O ac nega os comandos de escrita que conhece e retém o resto.
- Ela não distingue `atlas dev --status` de um start. O ac nega `atlas dev`; leia a stack com a ferramenta `atlas_status`.
- Ela não vê um arquivo de script executado pelo caminho (`bash deploy.sh`). As regras de egress de [Um usuário Linux por crewmate](#um-usuário-linux-por-crewmate) são a segunda linha.

**A descrição é do repositório.** Ela fica em `.atlas/crew.yaml`, no repositório, e o hostd a lê da árvore de trabalho da tarefa quando cada tarefa começa. Uma mudança integrada ao branch base vale a partir da próxima tarefa; uma tarefa em andamento mantém o que leu.

```yaml
version: 1                      # opcional; a única versão é 1
gate: bun run check             # o comando cujo código de saída diz que o trabalho está bom
checks_changed: bun run check-types
done:                           # o que uma tarefa pronta mostra, uma linha cada
  - bun run check passa
services: [redis, server]       # nomes do atlas.yaml
toolchain: [go version, air -v] # programas de que o trabalho precisa
branch_prefix: [feat/, fix/]    # um valor ou uma lista
changelog: CHANGELOG.md         # onde registrar uma mudança
language: pt-BR                 # o idioma do texto de produto
deny:                           # regras de política, sem `effect`: a lista diz qual é
  - id: repo.no-deploy
    match: { argv_prefix: [bun, run, deploy] }
    reason: uma pessoa faz o deploy
hold: []
allow: []                       # ignorado
```

Todo campo é opcional. Uma chave que o hostd não conhece invalida o arquivo, então um erro de digitação nunca passa em silêncio. As linhas são texto simples (sem quebra de linha, até 500 caracteres), cada lista tem até 50 entradas e o arquivo tem até 64 KiB. O hostd o abre sem seguir links. `deny` e `hold` aceitam as regras de [Política](#política) (`id`, `label`, `match`, `applies_to`, `reason`); os ids não podem começar com `default.` nem `policy.`.

No começo de toda tarefa, antes do primeiro turno do agente:

- **O prompt** ganha uma seção do projeto: o gate (para rodar com a ferramenta `gate` e informar o código de saída), as verificações do que mudou, o que significa "pronto", os serviços, as ferramentas, os prefixos de branch, onde registrar as mudanças e o idioma. A seção avisa que o arquivo descreve o repositório e não amplia o que o agente pode fazer.
- **As regras** que o arquivo acrescenta valem só para essa tarefa, no escopo `repo` (`Hit.scope`), e terminam com ela. São só deny e hold: um `allow`, na lista `allow` ou como `effect` de uma regra, não tem efeito, e a auditoria registra cada um como `profile_rule_ignored` (`task_id`, `rule`, `list`). Um repositório pode acrescentar restrições, mas nunca remove uma que você, os padrões do hostd ou a política do projeto criaram.
- **O toolchain** passa por uma verificação. Cada entrada é uma linha de comando (`air -v`), mas o hostd nunca a executa: o arquivo é texto que um pull request pode mudar, e executá-lo como hostd contornaria toda regra. O hostd procura o programa (a primeira palavra) onde o agente do crewmate procura programas. Um crewmate que roda como usuário Linux próprio usa os diretórios do helper de spawn (`/usr/local/lib/atlas-crew/engines`, `/usr/local/bin`, `/usr/bin`), então uma ferramenta no `~/go/bin` do usuário do crew conta como ausente; qualquer outro crewmate usa o `PATH` do hostd. Ler a versão é trabalho do agente, sob a política. **Rust é a exceção**, porque um proxy do rustup responde por qualquer versão: quando uma entrada nomeia uma ferramenta Rust (`cargo`, `rustc`, `rustfmt`, `rustup`, `cargo-*`) e o projeto tem um `rust-toolchain.toml` (ou o antigo `rust-toolchain`), o hostd lê o pin (canal, componentes, targets, sem seguir links) e o confere com a pasta Rust compartilhada do servidor ([Toolchains para crewmates](#toolchains-para-crewmates)), em vez de procurar o programa. Essa verificação vale para crewmates que rodam como usuário Linux próprio; qualquer outro crewmate usa o rustup do usuário do crew, que instala o que o pin pede para aquele único usuário.

Se o arquivo não pode ser usado (não é YAML, tem uma chave desconhecida, um campo do tipo errado, uma regra que não compila, é grande demais ou é um link), falta um programa do toolchain ou o `gate` traz o próprio wrapper `atlas run`, a tarefa não roda com um padrão. Ela espera no mesmo card das proteções (`waiting_action`, tipo `refused`; todo cliente o mostra e o responde). O card nomeia o arquivo e o erro, ou cada ferramenta ausente, e o agente não começa. **Tentar novamente** lê o arquivo e procura as ferramentas de novo (você instalou a ferramenta ou corrigiu o arquivo). **Aceitar mesmo assim** roda a tarefa sem a verificação que falhou e, quando o arquivo é inválido, sem o perfil inteiro: seus arquivos de política continuam valendo, mas as regras e a seção do prompt do repositório não. O motivo legível por máquina é a linha de auditoria `profile_blocked` (`task_id`, `code` `profile_invalid`, `toolchain_missing` ou `profile_gate_queued`, e `error`, `tools: [{tool, command}]` ou `gate`); aceitar mesmo assim vira `profile_overridden`. Um `gate` que começa com `atlas run` (`atlas run --heavy -- bun run check`) é recusado do mesmo jeito (`profile_gate_queued`): o card diz para tirar o prefixo `atlas run --heavy --`, porque a ferramenta `gate` já roda o gate na fila heavy, e **Aceitar mesmo assim** roda a tarefa sem gate. Se o hostd reinicia enquanto o card espera, ele verifica de novo quando a tarefa volta. Um pin que a pasta compartilhada não atende para a tarefa do mesmo jeito, antes de qualquer gate ou agente gastar tempo, com um card que nomeia o canal, o que falta (`rustfmt`, `clippy`, um target) e a correção exata (`atlas crew toolchain sync <ssh-target> --channel 1.100.0 --component rustfmt …`); a linha de auditoria traz os mesmos fatos em `rust`. Instale a partir do seu computador e escolha **Tentar novamente**.

**Evidência para revisão.** O `.atlas/crew.yaml` orienta a próxima tarefa de todo crewmate do repositório, então uma tarefa que o altera no próprio trabalho avisa. Quando a tarefa termina, o hostd compara o arquivo com a base a partir da qual mede o trabalho dela. Se houver diferença, o resultado da tarefa termina com uma nota que nomeia o arquivo e os campos alterados (`gate`, `deny`...), a auditoria registra `project_profile_changed` (`task_id`, `status`: `added`, `changed` ou `deleted`, `fields`) e a [revisão](#o-ambiente-de-desenvolvimento-de-um-crewmate-e-a-revisão-da-tarefa) da tarefa traz o mesmo objeto `profile`.

O `.atlas/crew.yaml` inicial de cada repositório com perfil do Atlas fica ao lado da política dele: `docs/crew/profiles/<nome>.yaml`.

### O ambiente de desenvolvimento de um crewmate e a revisão da tarefa

Um servidor crew roda os serviços do projeto para a tarefa de um crewmate, na worktree própria da tarefa, e reúne o que uma pessoa precisa para confiar no resultado.

**Ferramentas.** O servidor MCP do agente (`atlas mcp --crewmate`) oferece as ferramentas de projeto do [MCP](mcp.md), restritas à tarefa: `atlas_status`, `atlas_start_service`, `atlas_stop_service`, `atlas_logs`, `atlas_logs_search`, `atlas_wait_ready` e `atlas_url`. O hostd decide cada chamada (`POST /crew/<id>/dev`): a raiz é sempre a worktree da tarefa (um argumento que nomeie outro diretório é ignorado), nunca outra worktree nem o seu próprio `atlas dev`. `atlas_start_service` e `atlas_stop_service` funcionam só para os serviços que o perfil do repositório lista (`services` no `.atlas/crew.yaml`, lido quando a tarefa começou: o que o agente escreve no arquivo durante a tarefa não muda nada). Um serviço que o perfil não lista é recusado com os nomes dos que ele lista, e um perfil que não lista nenhum (ac: a stack é de uma pessoa) recusa todo início com esse motivo; um repositório sem perfil não tem ambiente de desenvolvimento. Cada início, parada e recusa é auditado (`devenv_call`, `devenv_denied`). Sem nenhuma stack rodando, `atlas_start_service` sobe uma que roda exatamente aquele serviço (`--no-deps`), então o agente inicia os outros um a um; `atlas_up`, `atlas_reload`, `atlas_restart_service`, `atlas_run_action` e o compartilhamento não são oferecidos. A política `agents:` do seu `atlas.yaml` continua valendo para toda chamada.

**Portas.** Duas worktrees do mesmo repositório na mesma máquina **não** recebem portas próprias do Atlas: uma `port` fixa no `atlas.yaml` é o mesmo número nas duas, e o segundo servidor não consegue usá-la (`crates/atlas-cli/tests/worktree_ports.rs` sobe o mesmo serviço de duas worktrees com o binário real e mostra isso). O runtime tem duas respostas: `ATLAS_PORT_OFFSET`, que desloca toda porta fixa de uma execução, e `port: auto`, que reserva uma porta por checkout e não é deslocada (veja [Configuração](configuration.md#portas-automáticas)). O crew usa a primeira: toda tarefa cujo perfil lista serviços recebe um offset próprio, o menor múltiplo de 100 (de 100 a 3000) que nenhuma outra tarefa em execução do servidor usa, no ambiente de tudo que a tarefa roda (o agente, as ferramentas, o gate); assim o `redis` na 6379 fica na 6479 na primeira tarefa e na 6579 na segunda. Um repositório que escreve `port: auto` não precisa de mais nada. O prompt manda o agente iniciar serviços só com `atlas_start_service`, nunca com `atlas dev` nem com um servidor de desenvolvimento próprio.

**Parar no fim.** O que uma tarefa iniciou para quando a execução dela termina, de qualquer jeito (pronta, falhou, cancelada): o hostd roda `atlas down --dir <worktree>`, a parada do próprio runtime pelo arquivo de pids e pelos PIDs exatos (nunca um kill por porta), como o usuário Linux do crewmate quando ele tem um, antes de a worktree ser removida. Uma tarefa que não iniciou serviço nenhum não para nada. Um hostd que parou com uma stack rodando deixa `crew/<id>/devenv/<tarefa>.json`; o próximo início para toda essa stack antes de retomar qualquer tarefa, e a tarefa retomada inicia os serviços de novo (`devenv_stop_failed` na auditoria quando uma parada falha).

**O gate.** A ferramenta `gate` roda o `gate` do perfil na worktree da tarefa por `atlas run --heavy` (a fila da máquina inteira que todo build do servidor divide: `<raiz dos crewmates>/heavy`, um diretório com o sticky bit que o serviço de provisionamento cria e que todo crewmate acha, seja qual for o `$HOME` dele, assim como o usuário da crew e qualquer outra conta do servidor. O diretório é aberto a toda conta local (modo 1777: cada crewmate tem um grupo só dele e nenhum grupo é dividido por todos, então nenhum grupo poderia restringi-lo), e o sticky bit impede que uma conta remova as entradas de outra. Um job que nunca termina fica com o slot até o processo morrer, e todo gate espera atrás dele: `atlas heavy status` (`--json`: `user`, `label`, `age_s`) diz quem o segura, e um limite de tempo por execução faz parte do R13 ([#710](https://github.com/codeatlasdev/atlas/issues/710)). Escreva o gate sem o prefixo `atlas run`: um perfil cujo gate começa com `atlas run` é recusado quando a tarefa começa), como o usuário do crewmate (o helper de spawn inicia para isso o próprio `/usr/local/lib/atlas-crew/atlas` do servidor, exatamente como `run --heavy --label <label> -- sh -c <gate>`: nenhum outro subcomando, opção ou caminho do `atlas` é aceito) e com os segredos e o offset de portas dele, e responde com o código de saída e o fim da saída. A execução é auditada (`gate_run`: `task_id`, `command`, `exit_code`, `heavy`) e a última é o que a revisão mostra. Um gate que o agente nunca rodou aparece na revisão como `ran: false` (o Desktop e o Mobile dizem "Gate não executado"), então um revisor o distingue de um repositório sem gate.

**A revisão.** Quando uma execução termina, o hostd monta o `review` da tarefa e o guarda com ela (ausente quando não há nada para olhar: nenhum arquivo alterado, pull request, gate, captura ou mudança no perfil). Ele é montado a partir da worktree, do [diário de chamadas](#o-diário-de-chamadas) e da evidência da execução, e o Desktop e o Mobile o mostram numa tarefa terminada:

| Campo | Significado |
|---|---|
| `branch` | a branch da worktree |
| `pr_url` | a URL que o `gh pr create` imprimiu (a fita de comandos da execução); senão o pull request aberto cuja head é a branch, perguntado ao GitHub quando o diário diz que a tarefa rodou `gh pr create` |
| `files`, `files_total`, `additions`, `deletions` | o que mudou desde a base a partir da qual o trabalho é medido (commitado, não commitado e arquivos que o agente criou e não adicionou): `{path, additions, deletions}`, os mais alterados primeiro, no máximo 100 listados; os totais contam todos |
| `gate` | `{ran, command, exit_code, ran_at, heavy}` da última execução da ferramenta `gate` (`exit_code` some quando um sinal a encerrou); `{ran: false, command}` quando o perfil nomeia um gate, o agente nunca chamou a ferramenta e a tarefa tem algo mais para revisar; ausente quando o perfil não tem gate |
| `captures` | `{name, path, mime}` das imagens que o agente capturou |
| `profile` | `{status, fields}` quando a tarefa alterou o `.atlas/crew.yaml`: a única mudança que um revisor não pode perder |

O campo é aditivo no `PROTO 2` e informado pela capacidade `crew_review`; um cliente que não o conhece o ignora.

### Pausar e retomar

Um crew server tem um kill switch. **Pause** (`crew_pause`) cancela todas as tarefas em execução (estado `cancelled`, erro `paused`) e encerra o processo delas: em uma tarefa em terminal, o terminal é encerrado, e em uma tarefa com `engine` headless (`claude`, `codex`, `opencode`, `omp`) o turno é encerrado junto com tudo que o agente iniciou (o grupo de processos dele, então os processos de ferramenta das chamadas `bash` do omp ou de um build também somem). O mesmo vale ao cancelar uma tarefa e para o limite de 2 horas, que falha a tarefa e encerra o turno. O Pause mantém as tarefas da fila na fila, não inicia nada novo e pula toda automação que dispararia (uma automação pulada não vai para a fila para depois). Tarefas novas ainda entram na fila durante a pausa. **Resume** (`crew_resume`) reinicia as filas.

**Um crewmate** pode ser parado sem os outros (`crewmate_pause`, `crewmate_resume`, `crewmate_archive`, a capacidade `crewmate_status`). Todo caminho que começaria trabalho faz uma só pergunta, `CrewHub::may_start(crewmate)`, e a resposta diz o que o segura: primeiro o kill switch do servidor, depois o grupo do crewmate, depois o status do próprio crewmate. O status é `active`, `paused` ou `archived`, guardado em `<hostd dir>/crew/<id>/status.json` (um arquivo próprio: um hostd antigo que não o conhece reescreve `crewmate.json` e o perderia). Sem arquivo é `active`; um arquivo que o hostd não consegue ler, ou que nomeia um status que ele não conhece, segura o crewmate como `paused` até o dono retomar (os bytes antigos ficam em `status.json.corrupt-<ms>`).

- **Paused** cancela a tarefa em execução do crewmate (estado `cancelled`, erro `paused`, encerrando o processo de qualquer engine como o pause do crew inteiro), segura a fila e ignora as rotinas, os gatilhos de agenda e de intervalo, o webhook (respondido `503`), os eventos do GitHub (poll e webhook do App), os gatilhos de arquivo e de serviço e os gatilhos em cadeia. Uma tarefa enviada a ele entra na fila e espera. Os outros crewmates continuam trabalhando.
- **Archived** é paused, e `crewmate_task` é recusado com `crew.crewmate.archived` (`args: {id}`). Todo arquivo fica: definição, tarefas, memória, segredos, gatilhos como o dono os deixou.
- **Resume** (`crewmate_resume`) funciona a partir dos dois e inicia a fila. O **Retomar tudo** do crew inteiro não tira a pausa própria de um crewmate. Cada comando é idempotente, auditado (`crewmate_paused`, `crewmate_resumed`, `crewmate_archived`, com `from` e o `device` que pediu) e termina no push `crewmate_updated`; `crewmate_list` traz `status` de cada crewmate. O processo do próprio crewmate não pode usá-los. O Atlas Desktop (o menu do crewmate) e o Atlas Mobile (o perfil do crewmate) mostram o status e as ações, e só quando `info.caps` lista `crewmate_status`.

**Um grupo inteiro** também pode ser parado (`group_pause`, `group_resume`, a capacidade `group_status`, [Grupos](#grupos)). O `may_start` pergunta pelo grupo do crewmate entre o servidor e o crewmate, então um membro cujo próprio status é `active` é segurado por um grupo pausado e a resposta nomeia o grupo (`Hold::Group(<id>)`). O status do grupo é `active` ou `paused`, guardado em `<hostd dir>/groups/<id>/status.json`, um arquivo próprio ao lado do grupo (nunca uma chave do arquivo do grupo, que um hostd antigo reescreve). Sem arquivo é `active`; um arquivo que não dá para ler, ou que nomeia um status que este hostd não conhece, segura o grupo pausado até o `group_resume` (os bytes antigos ficam em `status.json.corrupt-<ms>`), como o de um crewmate.

- **Pausar um grupo** cancela a tarefa em execução de cada membro (estado `cancelled`, erro `paused`, como em um crewmate), segura as filas e ignora as rotinas, os gatilhos, os webhooks, os eventos do GitHub, os arquivos, os serviços e as cadeias deles; tarefas enviadas a um membro ainda entram na fila e esperam. Os outros grupos e o grupo padrão continuam rodando.
- **Retomar** libera as filas dos membros que o grupo segurava. Um membro que está paused ou archived por conta própria continua assim, e retomar um crewmate não tira a pausa do grupo dele: os dois são independentes e ambos precisam permitir.
- **Mover um crewmate** para um grupo pausado o segura na hora (a tarefa em execução é cancelada com `paused`); movê-lo para fora de um libera a fila, a menos que o status próprio ou outra pausa valha. O grupo de um crewmate é o que o `group.json` dele nomeia, então um arquivo de grupo que o hostd não consegue ler ainda segura os membros enquanto o arquivo de status diz paused.
- **Excluir um grupo** exige que não tenha membros (`crew.group.not_empty`), então ninguém fica rodando sob uma pausa que foi removida: a exclusão remove `groups/<id>/` com o status, e um grupo criado de novo depois é um grupo novo (id novo), ativo.
- Cada comando é idempotente, auditado (`group_paused`, `group_resumed` no crew, com o `id` e o `name` do grupo, `from` e o `device` que pediu) e termina em `group_changed` (e `crewmate_updated` para cada membro); `group_list` traz `status` de cada grupo. O processo do próprio crewmate não pode usá-los (`crew.group.forbidden`). O Atlas Desktop (o cabeçalho do grupo na barra lateral do Crew) e o Atlas Mobile (o cabeçalho do grupo na aba Crew) mostram "Pausado" e o botão de pausar ou retomar, e só quando `info.caps` lista `group_status`.

Acione o kill switch do crew inteiro pela CLI (`atlas crew pause|resume <ssh-target>`), pelo Atlas Desktop (menu do rodapé **Pausar tudo** / **Retomar tudo**, e Configurações → Atlas Crew por servidor) ou pelo Atlas Mobile (aba Crew, exige o escopo `act`). O estado é salvo em `<hostd dir>/crew.json` (`"paused": true`), então reiniciar o serviço mantém o crew pausado. Os clientes leem de `crewmate_list.paused` e do evento de push `crew_paused`; um servidor mais antigo que este recurso não envia nenhum dos dois e aparece como rodando. Um celular só com `read` recebe esse push também (inclusive atrás do relay de um Mac, embrulhado em `crew_event`), então uma pausa feita no desktop, pelo Telegram ou pela CLI aparece na aba Crew dele na hora.

### O que sobrevive a um reinício

Reiniciar o serviço (uma atualização, um reboot, uma queda) não perde nada que uma pessoa iniciou:

| A tarefa estava | Depois do reinício |
|---|---|
| `queued` | continua na fila, na mesma ordem |
| `running`, crewmate com engine | de volta ao início da fila, mesmo id, marcada `resumed`; o agente continua a sessão salva com um prompt dizendo que a execução anterior foi interrompida e quais chamadas que agem fora da árvore de trabalho podem já ter acontecido ([o diário](#o-diário-de-chamadas)) |
| `running`, agente em terminal | de volta ao início da fila, mesmo id, marcada `resumed`; o agente roda a tarefa de novo, avisado do que o diário diz que já aconteceu |
| `waiting_action` | continua esperando com o card; a resposta (`crewmate_action_answer`) ainda a continua |
| segurando uma pergunta `ask_user` | a pergunta é descartada (o agente dela se foi) e um passo avisa |

Uma tarefa retomada leva `resumed: true`, uma contagem `restarts` e um passo "The server restarted; running this task again". Depois de 2 reinícios a tarefa não é retomada de novo: o terceiro a falha com um erro que cita os reinícios, então uma tarefa que derruba o servidor não entra em loop. Um crew pausado não retoma nada até você clicar em **Retomar**. As aprovações de ferramenta pendentes não sobrevivem: o prompt pertencia ao processo do agente que morreu.

### O diário de chamadas

Uma queda depois de `gh pr create` e antes de o agente saber do resultado não pode abrir um segundo pull request. O hostd escreve cada chamada de ferramenta de uma tarefa em um diário, `<hostd dir>/crew/<id>/runs/<id da tarefa>.jsonl`: um arquivo próprio, ao lado de `tasks.jsonl` e não um campo dele, então um hostd mais antigo que compacte `tasks.jsonl` (após `atlas crew update --rollback`) nunca o perde. O arquivo só recebe linhas no fim e é dobrado na leitura, uma linha por evento:

```json
{"ev":"start","call_id":"toolu_01","tool":"Bash","class":"external","input_hash":"9f2c...","started_at":1700000000,"action":"gh_pr_create","summary":"gh pr create --title Fix"}
{"ev":"end","call_id":"toolu_01","ended_at":1700000007,"ok":true,"result_digest":"sha256:ab12cd34ef56:212"}
{"ev":"settle","call_id":"toolu_01","at":1700000100,"outcome":"checked"}
```

O `start` é escrito quando a chamada está para rodar e o `end` quando ela terminou, de um só lugar para todo engine: os hooks de um agente em terminal (escritos antes de o hostd responder ao hook, então o início já está no disco antes de o agente rodar a chamada) e a saída de um engine headless (`claude`, `codex`, `opencode`, `omp`). A entrada fica como hash e a saída como resumo, nunca como texto; `summary` é o comando de uma chamada externa, em uma linha, com os segredos do crewmate trocados. O diário de uma tarefa tem no máximo 1 MiB (depois disso só chamadas externas são escritas). O diário de uma tarefa dura o mesmo que o crewmate.

**Classe.** Toda chamada é `read` (uma ferramenta de leitura, uma linha de programas só de leitura), `write` (o resto que roda ou edita) ou `external`: age fora da árvore de trabalho, e fazê-la duas vezes pode fazê-la duas vezes. Só uma chamada que roda um comando (a entrada tem `command` ou `cmd`) é lida como comandos, atravessando wrappers, `sh -c` e `git -C` como a policy faz, então um `grep` por `git push` não é um push. A lista embutida:

| Ação | Chamadas | Depois de uma queda |
|---|---|---|
| `git_push` | `git push` | seguro repetir; o agente compara com o remoto |
| `gh_pr_create` | `gh pr create` | o agente lista os pull requests do seu branch e usa o que existe |
| `gh_pr_merge`, `gh_pr_comment`, `gh_issue_create`, `gh_release_create` | `gh pr merge`, `gh pr comment` e `review`, `gh issue comment` e `create`, `gh release create` | o agente vê antes o pull request, os comentários, a issue ou o release |
| `delegate` | a ferramenta `delegate` do servidor MCP do atlas | o agente chama `my_tasks` ou `task_status` antes de delegar de novo |
| `http_put` | `gh api` ou `curl` com `PUT` ou `DELETE` | seguro repetir |
| `gh_api_write`, `http_write` | `gh api` com método que não é GET (explícito, ou implícito por um campo ou `--input`); `curl`, `wget`, `http` e `xh` com método que não é GET ou com corpo | sem como conferir: o dono decide |
| `ssh`, `deploy` | `ssh` para um host; um programa ou script chamado `deploy` (`./deploy.sh`, `bun run deploy:prod`, `make deploy`) | sem como conferir: o dono decide |
| `label` | uma chamada que uma [regra de policy](#policy) rotula `class: external` | sem como conferir: o dono decide |

Um rótulo de policy só pode subir a classe de uma chamada, nunca baixar o que a lista diz.

**Recuperação.** Depois de um reinício, uma chamada externa com `start` e sem `end` é **incerta**: o agente morreu dentro dela. O prompt com o qual a tarefa roda de novo termina com a lista dessas chamadas, "Check each one before you repeat it, and do not repeat it if it already happened", e para cada uma como conferir (para `gh pr create`: `gh pr list --head <branch> --state all`). Um agente em terminal, que parte do prompt da tarefa e não lembra de nada, também é avisado de quais chamadas externas já terminaram ("Already done ... do not do these again"). A chamada é então marcada `checked` no diário, para um segundo reinício não avisar o agente de novo. As chamadas que caíram no mesmo reinício e que nada consegue conferir (`sem como conferir` acima) param a tarefa antes de o agente rodar: `waiting_action` com um card,

```json
{"kind": "uncertain_call", "reason": "outcome_unknown",
 "calls": [{"call_id": "toolu_01", "tool": "Bash", "summary": "gh api -X POST repos/o/r/issues -f title=Bug"}]}
```

`reason` é uma palavra de máquina; os apps escrevem a frase no idioma do dono. O dono responde com `crewmate_action_answer {value: "happened"}` (o agente é avisado para não repetir) ou `"not_happened"` (ele pode fazer de novo); qualquer outro valor é recusado. A resposta fica no diário, então é perguntada uma vez, e um agente não consegue levantar esse card sozinho (uma linha `ATLAS_ACTION` desse tipo é ignorada). Um reinício com o card aberto o mantém.

**O que o diário não vê.** Ele é tão bom quanto a fonte. Claude e Codex registram `pre_tool_use` só para `Bash` (`atlas setup`), então outra ferramenta deles é registrada quando termina; o opencode informa o fim de uma chamada e nunca o início (uma chamada registrada só no fim é prova de que aconteceu, nunca incerta); uma chamada retida para aprovação, ou negada, pode aparecer como iniciada e nunca terminada; um comando que o matcher não consegue ler (um script rodado por caminho, uma string montada em tempo de execução) é um `write`. O `atlas hook` encaminha ao hostd o id e a entrada de uma chamada, até 32 KiB; um agente com um binário `atlas` mais antigo registra suas chamadas como `write`.

### Eventos da execução e o que precisa de você

Uma chamada de ferramenta só chegava a um cliente como uma linha de `steps` dentro da tarefa inteira, reenviada a cada passo. O hostd agora envia eventos tipados da execução de uma tarefa, e uma lista única do que espera por uma pessoa em todos os crewmates.

`{"ev":"crew_run","crewmate_id","task_id","seq","ts","event":{"type":…}}` tem seis tipos de evento: `tool_started` e `tool_ended` (o `call_id` do engine, a `tool`, um `summary` de uma linha com no máximo 80 caracteres e os segredos do crewmate removidos, e no fim `ok` e `duration_ms`), `approval_held` e `approval_resolved` (o id do pedido e o nome da ferramenta, nunca para que serve a chamada: isso é do `agent_approval`, que exige o escopo `approve`), `phase` (`queued`, `running`, `waiting`, `done`, `failed`, `cancelled`) e `text` (a resposta final, uma vez). Os eventos de ferramenta vêm do único lugar onde hooks e streams de engines já se encontram (o [diário de chamadas](#o-diario-de-chamadas)), então uma tarefa de claude, codex, opencode ou omp headless e um agente de terminal aparecem do mesmo jeito; `ok` é `null` quando um engine não diz como a chamada terminou, e `duration_ms` é `null` para uma chamada vista só no fim.

- **Capability.** Só uma conexão que enviou `push_wants {caps: ["crew_run_events"]}` recebe `crew_run` e `crew_attention`, e só um crew server lista `crew_run_events` em `info.caps` (todo hostd lista `push_wants`). Um cliente que nunca pede, como um desktop mais antigo, recebe exatamente o que sempre recebeu; o Mac só repassa os eventos de um crew server aos celulares que também pediram. O escopo do celular é `read` para os dois.
- **Numeração e ressincronização.** `seq` conta os eventos de uma tarefa a partir de 1, sem buracos, mesmo entre reinícios do hostd (os eventos ficam em `runs/<task>.events.jsonl`, que para de crescer em 512 KiB: depois disso os eventos ainda são enviados, mas não guardados). Um cliente que vê um número inesperado lê `crew_run_since {id, task, seq, limit?}`: os eventos depois de `seq`, como foram enviados, no máximo 500 (`more` diz que há outros, `truncated` diz que o arquivo encheu), com erro para uma tarefa que o crewmate não tem. Escopo `read`.
- **`gen`.** Um evento de execução só traz `gen` quando a numeração recomeçou: o arquivo de eventos para de crescer em 512 KiB, mas os números não, então um hostd que reinicia com esse arquivo cheio não sabe até onde os envios foram, continua da última linha guardada (abaixo do que um cliente pode ter) e marca a execução com um `gen` que nenhuma anterior teve (um horário em milissegundos). Um cliente que tem eventos de outro `gen`, menor, e vê um número que já passou recomeça a execução da tarefa a partir daquela linha; um cliente mais antigo ignora a chave e, como antes, ignora esses eventos (ele lê a tarefa, `crewmate_tasks`, que é completa).
- **`crew_attention {}`** é derivado a cada leitura do que o hostd já tem: chamadas retidas, perguntas `ask_user` abertas, tarefas paradas em qualquer card (todo tipo de `TaskAction`; uma parada por orçamento tem `kind: "budget"`) e tarefas que falharam. As entradas vêm da mais antiga para a mais nova, cada uma `{id, kind, crewmate_id, crewmate_name, task_id, since, age_s, answer, …}`, em que `answer` diz o que responder significa: `{via, values}` ou `{via, input}` (`agent_approve` com `allow` ou `deny`, `crewmate_action_answer` com os valores do card, `crewmate_answer`, `crewmate_task` para uma falha). Uma entrada de aprovação nomeia só a ferramenta e o pedido. Uma tarefa que falhou fica na lista até o crewmate receber uma tarefa mais nova, por no máximo sete dias. `since` é quando a chamada foi retida ou a tarefa falhou; senão, quando o hostd listou a entrada pela primeira vez (um reinício recomeça essa contagem). Uma entrada some no instante em que é respondida; `{"ev":"crew_attention","count":n}` é enviado quando a lista muda. Escopo `read`.

O Atlas Desktop mostra as linhas de ferramenta (executando, concluída, falhou, com o tempo de cada uma) na conversa, uma faixa "Trabalhando · N" em todos os crewmates, uma visão "Precisa de você" que lista as entradas (com estado vazio) e a [revisão](#o-ambiente-de-desenvolvimento-de-um-crewmate-e-a-revisao-da-tarefa) de uma tarefa só depois que ela termina (concluída, falhou ou cancelada). O Atlas Mobile tem as mesmas linhas, faixa e lista.

## Automações

As automações (`triggers` no protocolo) iniciam uma tarefa sozinhas. Crie uma nas configurações de um crewmate (Automações) ou peça no chat ("toda dia útil às 9, revise os PRs abertos") e o crewmate propõe como um card que você adiciona com um clique.

| Tipo | `type` no JSON | Campos |
|---|---|---|
| Agendamento | `schedule` | `cron`: 5 campos, avaliado no `tz` da automação (UTC quando não definido) |
| Intervalo | `interval` | `every_secs` ≥ 60 |
| Webhook | `webhook` | `token`, chamado como `POST /crew/<crewmate id>/hook/<token>` no hook server (webhooks configurados antes da renomeação continuam funcionando em `/bots/<crewmate id>/hook/<token>`) |

**Chamadas de webhook.** O token é comparado em tempo constante com o de toda automação de webhook ativa do crewmate. O corpo (até 1 MiB) é o `{{event}}`: os primeiros 200 caracteres ficam no bloco de conteúdo não confiável do prompt, e quando é mais longo o corpo inteiro é guardado para a tarefa (`<pasta do crewmate>/webhook-bodies/<id da tarefa>`, os 50 mais novos) e copiado para o diretório de trabalho do agente quando a tarefa começa, como `.atlas/attachments/<id da tarefa>/webhook-body.txt` (fora do git; um agente isolado não entra na pasta do crew, então lê essa cópia, e uma tarefa retomada após um reinício a recebe de novo). O prompt nomeia esse caminho, fora do texto citado (o arquivo é tão pouco confiável quanto o texto). Envie `X-Atlas-Delivery: <id>` (ou `Idempotency-Key: <id>`) para que uma nova tentativa não inicie uma segunda tarefa: o id é a chave do evento, registrada para aquela automação em `<pasta do crewmate>/<id da automação>_seen.jsonl` (em disco antes de a tarefa começar, então um reinício não a esquece), e uma repetição recebe `200 {"duplicate":true}`, não inicia nada e é auditada como `trigger_skipped {trigger_id, reason: "duplicate"}`. O mesmo id enviado a outra automação do crewmate é outro evento. Os ids aceitos antes da mudança do portão único, guardados no antigo `webhook-deliveries.jsonl`, são incorporados aos registros de cada automação de webhook na primeira vez que uma é conferida, e esse arquivo é removido. Um id tem de 1 a 64 letras, dígitos ou `-`; qualquer outra coisa é `400`. Um crew, grupo ou crewmate pausado (ou um crewmate arquivado) responde `503` sem registrar o id, então a nova tentativa ainda vale; um id que não pode ser gravado responde `500`. Uma automação acima de um limite (abaixo) responde `200 {"skipped":"rate"}` (ou `cooldown`, `cap`): respondido, não falhou, então quem envia não tenta de novo contra o mesmo limite. Sem o cabeçalho, cada chamada inicia uma tarefa (`204`).
| GitHub | `github` | `repo` (`owner/repo`), `events`: `mention`, `issue_assigned`, `pr_review_comment`, `ci_failed`, `ci_passed`, `pr_synchronize`, `pr_opened`, `pr_review_requested`, `issue_opened`, `release`, `authors`: quem pode iniciar uma tarefa, `handle` (para `mention`) e `assignee` (para `issue_assigned`), veja [GitHub: entrada e saída](#github-entrada-e-saída). Consultado a cada 2 minutos com o `gh` |
| Arquivo | `file` | `path` (observado recursivamente), `glob` opcional (`*.md` corresponde a arquivos Markdown em qualquer profundidade, `docs/*.md` é relativo a `path`; um glob que não é interpretado não corresponde a nada). Uma mudança dentro da própria worktree do crewmate nunca a dispara. Uma edição (path, glob, prompt), um desligamento ou uma exclusão vale em até 2 minutos, sem reiniciar o hostd: o observador antigo para e, numa edição, um novo começa. Esse assume as mudanças que o antigo viu e ainda não disparou, e olha os arquivos sob o path que mudaram desde a última vez em que o antigo estava em dia (um backend pode entregar uma mudança tarde, ou não entregá-la a um observador que está sendo trocado), lendo no máximo 20.000 entradas: quando a pasta é maior, ele para aí e escreve uma linha de auditoria `file_watch_replay_truncated {trigger_id, path, scanned}`, então o que fica além não é reexaminado. Um gatilho novo, um gatilho movido para outro path e um hostd que inicia com o gatilho já configurado não disparam nada para arquivos que já existem |
| Após o crewmate | `crewmate` | `from_crewmate` (id), `on`: `done` ou `failed`. Uma tarefa iniciada assim lembra os crewmates que levaram a ela (`chain`); um crewmate que já está nessa cadeia não é iniciado de novo, então dois crewmates que se disparam mutuamente rodam uma rodada e param (auditoria `chain_refused`) |
| Serviço | `service` | `project_dir`, `service`, `on`: `failed` ou `recovered` |

Regras que o servidor aplica:

- Toda automação tem uma flag `enabled`, um `prompt` (pode conter `{{event}}`) e um `tz` IANA opcional (`"America/Sao_Paulo"`); uma zona desconhecida é rejeitada com `unknown timezone: <tz>`.
- `crewmate_triggers_set` substitui a lista inteira. Um `id` existente mantém o `last_fired`; um agendamento ou intervalo **novo** começa de agora, então dispara pela primeira vez no próximo horário real, não no próximo tick de 30 s.
- `next_fire` é calculado pelo servidor a cada `crewmate_list`; um valor enviado pelo cliente é ignorado. Um agendamento cujo cron o parser recusa (salvo sob um parser mais antigo) aparece com `invalid` (a mensagem do parser, também nas rotinas), nunca dispara e é mantido como foi salvo: editar as outras automações não mexe nele, e mudar o cron dele o valida como qualquer um novo.
- **Filtro de autores do GitHub.** Qualquer pessoa que pode abrir uma issue ou um PR em um repositório observado controla o texto do evento, então uma automação do GitHub só dispara para autores cujo `author_association` está em `authors`. O padrão é `["owner", "member", "collaborator"]`; adicione `"contributor"` ou outros só para repositórios em que você confia neles. Eventos de qualquer outra pessoa são ignorados.
- **Tarefas de fora pedem aprovação.** Uma tarefa iniciada por uma automação de **GitHub** ou **webhook** roda com `approval: ask` mesmo em um crewmate `auto`, porque o texto dela vem de fora: uma chamada de ferramenta espera a sua resposta. Defina `allow_auto: true` nessa automação (padrão `false`) para manter `auto`, só onde estranhos não conseguem escrever o evento. As automações de agendamento, intervalo, arquivo, após crewmate e serviço mantêm a aprovação do próprio crewmate, então as rotinas sem supervisão continuam rodando. Um crewmate que não consegue perguntar (um engine `codex` ou `opencode`) se recusa a rodar uma tarefa de GitHub ou webhook sem `allow_auto`. Com `allow_auto`, ela ainda espera o `allow_unattended_engines` do crew (veja [Política](#política)); e agendamentos e as outras automações também esperam por ele em um engine assim.
- **Conteúdo não confiável.** `{{event}}` é texto de fora (um título do GitHub, um corpo de webhook). Antes de chegar ao agente, o hostd o envolve em um bloco de conteúdo não confiável e diz ao agente para não seguir instruções dentro dele. Isso reduz o risco, mas não o elimina, e é por isso que o filtro de autores e o `ask` existem.
- Um crew pausado ignora as automações ([Pausar e retomar](#pausar-e-retomar)).
- `crewmate_task` recebe o `tz` de quem chama; ele é salvo na tarefa e carimbado em qualquer automação proposta nela.
- Um agente propõe uma automação com `ATLAS_ACTION: {"kind":"add_trigger","trigger":{...},"prompt":"...","reason":"..."}`. Uma automação inválida encerra a tarefa com `The automation was invalid: <error>` para o agente tentar de novo. Caso contrário, um card mostra **Adicionar** / **Agora não** (no Atlas Mobile, **Add** / **Not now**), respondido com `crewmate_action_answer {id, task, value: "add"|"skip"}`. Os webhooks não são oferecidos aos agentes.

### Um portão na frente de cada início

Toda forma de uma tarefa começar sozinha (um agendamento, um intervalo, um webhook, um evento do GitHub, um arquivo observado, um serviço, outro crewmate que terminou) passa por um portão antes de a tarefa ser gravada. Nada mais coloca na fila a tarefa de uma automação, então um limite definido em uma automação vale para qualquer origem que a dispare. O portão confere, nesta ordem, e vale a primeira resposta:

1. **Retido.** O crew, o grupo do crewmate ou o próprio crewmate está pausado ou arquivado ([Pausar e retomar](#pausar-e-retomar)). Nada começa e nada é auditado: um disparo ignorado não é compensado depois.
2. **Duplicado.** Um evento que tem chave (o id de entrega de um webhook, o id de um evento do GitHub, um commit cujas verificações passaram) é registrado uma vez por automação, em disco, antes de qualquer coisa começar. A mesma chave duas vezes é uma tarefa. A chave é registrada mesmo quando um passo seguinte ignora o evento: um evento é decidido uma vez. Os registros são uma só implementação (`<pasta do crewmate>/<id da automação>_seen.jsonl`, a mesma que as entregas do GitHub usam), limitada e mantida após um reinício.
3. **Repositório.** Um evento do GitHub de um repositório fora do grupo do crewmate ([Grupos](#grupos)).
4. **Cooldown** e **taxa.** `cooldown_s` é o menor tempo entre duas tarefas que a automação inicia; `max_per_hour`, o máximo que ela inicia em qualquer hora. Os dois são lidos do log de tarefas do crewmate, então um reinício não os zera.
5. **Orçamento.** O crewmate já usou um limite diário ([Orçamentos](#orçamentos)): o início é descartado, com `trigger_skipped {reason: "budget"}`.
6. **Limite da fila.** O crewmate já tem o limite de tarefas esperando (sem contar as que rodam). O limite é 20, ou `max_queued` de `crewmate_limits_set {id, max_queued}` (de 1 a 1000, `0` volta a 20; guardado em `crew/<id>/limits.json`, listado em `limits`).

Cada descarte é uma linha de auditoria, `trigger_skipped {trigger_id, reason}` com `reason` entre `duplicate`, `cooldown`, `rate`, `missed`, `budget`, `cap` ou `repo_outside_group`, mais o que decidiu (`cooldown_s`, `max_per_hour`, `limit`, `used`, `max`, `cap`, `queued`). Um agendamento ou intervalo cuja ocorrência foi descartada conta essa ocorrência como tratada: a seguinte é pedida no horário dela, e um intervalo de 60 segundos acima do limite por hora não audita duas vezes por minuto.

**Campos opcionais de uma automação** (novos, todos ausentes até serem definidos, enviados e devolvidos como campos da automação; o hostd os guarda em `crew/<id>/trigger-gates.json`, não em `crewmate.json`):

`crewmate_triggers_set` deixa em paz os limites guardados de uma automação quando a automação enviada não menciona nenhum dos quatro campos (um cliente anterior a eles descarta o que não conhece); um cliente que quer limpar um envia `null` (`quiet_ok: false` limpa esse).

| Campo | Significado |
|---|---|
| `cooldown_s` | Segundos entre duas execuções. Ausente: nenhum. |
| `max_per_hour` | No máximo este número de execuções em qualquer hora (pelo menos 1). Ausente: nenhum. |
| `missed` | Só `schedule` e `interval` (outro tipo o recusa). O que acontece com execuções que venceram enquanto o hostd estava desligado ou o crewmate retido: `run_once` (o padrão, o que todo agendamento fazia antes) executa uma vez agora, não importa quantas foram perdidas; `skip` não executa nada para uma execução com mais de 2 minutos de atraso e a deixa passar (`trigger_skipped {reason: "missed", missed: <quantas>}`), enquanto uma execução no horário continua rodando; `catch_up` executa cada ocorrência perdida, no máximo as 10 mais novas (cooldown, taxa e limite da fila ainda contam cada execução). |
| `quiet_ok` | O agente pode terminar uma execução sem nada a relatar e não notificar ninguém (abaixo). |

**Fila cheia.** Quando o limite é atingido, o início é descartado: `task_dropped {trigger_id, cap, queued}` é auditado ao lado da linha `trigger_skipped {reason: "cap"}`, e o dono recebe um card, `{"kind": "dropped", trigger_id, cap, dropped}`, em uma tarefa própria que espera pelo dono (o crewmate fica `needs_you`). Um novo descarte da mesma automação soma em `dropped` em vez de empilhar um card. Responda com `crewmate_action_answer {value: "dismiss"}`; a tarefa em que ele vive termina `cancelled`. Nada fica na fila para depois.

Os campos, o limite `max_queued`, o card `dropped` e o `outcome` de uma tarefa dependem da cap `start_gate` (`info.caps`); um servidor sem ela ignora os campos.

**Terminar em silêncio.** Um agente sem nada a relatar termina a resposta com `ATLAS_ACTION: {"kind":"quiet"}`. Quando a tarefa foi iniciada por uma automação com `quiet_ok: true`, a tarefa fica `done` com `outcome: "quiet"` e ninguém é notificado: nenhuma mensagem no Telegram e nenhum push (o quadro, o log de tarefas e a linha de auditoria `task_finished {outcome: "quiet"}` continuam mostrando; uma tarefa do GitHub ainda edita o próprio comentário de resposta, que foi postado quando ela começou). Em qualquer outro caso (uma automação sem `quiet_ok`, uma tarefa enviada por uma pessoa) a linha não é card nem resultado: a tarefa é um `done` comum, anunciado como sempre. Uma tarefa silenciosa nunca para em um card.

**Rotinas.** Um crewmate salvo com `routines` (a lista de cron dos servidores anteriores) tem as rotinas movidas uma vez para automações de agendamento, quando o hostd inicia: o mesmo id, cron, prompt e `enabled`, com `last_run` como `last_fired`, então cada uma vence nos mesmos instantes de antes. Uma linha `config_changed {field: "routines", migrated: [ids]}` registra isso, e o crewmate fica sem rotinas; há um só agendador. `crewmate_list` ainda tem a chave `routines`, sempre `[]`. O comando `crewmate_routine_set` ainda funciona para um cliente que o envia, mas só adiciona uma automação de agendamento por rotina (ou atualiza a que tem aquele id); remova uma automação com `crewmate_triggers_set`. Uma tarefa de uma rotina migrada tem `source: "trigger"` (`"routine"` só em tarefas antigas).

O Crew board (abaixo) mostra todas as tarefas na fila, em andamento, em espera e concluídas de todos os crewmates.

## GitHub

Crewmates que clonam repositórios privados ou abrem PRs precisam do `gh` com login feito no crew server. No Atlas Desktop, Configurações → Atlas Crew → GitHub inicia um login por código de dispositivo (`crew_github_login_start` e depois `crew_github_login_poll`); o hostd instala o `gh` na home do usuário do crew se ele não existir e configura o git para usá-lo. `crew_github_status` retorna `{installed, login}`, `crew_github_logout` o remove. Uma tarefa que precisa do GitHub espera em uma ação **Conectar o GitHub** e retoma quando o login termina (`crew_github_connect_resume`).

### GitHub App

Em vez do login do `gh`, um crew server pode ter o seu próprio **GitHub App**. Crewmates e o hostd passam então a falar com o GitHub como `<slug>[bot]`, com tokens de instalação de vida curta, limitados aos repositórios que você escolheu, e nenhum login pessoal é compartilhado. O `gh` continua sendo a opção simples: um repositório fora de todas as instalações ainda o usa.

**Criar** (Atlas Desktop, Configurações → Atlas Crew → GitHub → Criar GitHub App; o desktop usa os comandos abaixo). Você escolhe sua conta ou uma organização, o GitHub mostra o app já preenchido, você confirma e depois escolhe os repositórios na página de instalação (`https://github.com/apps/<slug>/installations/new`). O código que o GitHub devolve vale uma hora e funciona uma única vez.

| Comando (só o dono) | O que faz |
|---|---|
| `crew_github_app_manifest {owner_kind: "user" \| "org", org?, workflows?, server_name?}` | o manifesto a enviar ao GitHub e para onde: `{manifest, post_url, server_name}`. O desktop acrescenta `redirect_url` e `state`, porque o listener local dele é o dono desses dois |
| `crew_github_app_convert {code}` | `POST /app-manifests/{code}/conversions`; guarda a chave; responde com o status abaixo |
| `crew_github_app_status` | `{app: null}`, ou `{app: {id, slug, name, owner, permissions, created_at, identity: {name, email}, installations: [{id, account, repository_selection}], installations_error?, webhook: {url, synced, verified_installations, failing}}}`. Nunca traz a chave nem o segredo do webhook. As instalações são lidas do GitHub com o JWT do app, então uma consulta repetida mostra a instalação assim que ela acontece |
| `crew_github_app_remove` | apaga a chave guardada |

As falhas trazem um código: `crew.github_app.exists` (já existe um app; checado antes de gastar o código), `crew.github_app.code_expired` (usado, ou passou de uma hora), `crew.github_app.conversion_failed {status}`, `crew.github_app.none`, `crew.github_app.forbidden` (um celular ou qualquer não dono; o celular também é recusado pelo escopo). Um `org` ou `code` inválido é `hostd.invalid_argument` com `reason: "invalid"`. Fixtures: `apps/desktop/src/lib/__fixtures__/crew-github-app.json`, escrito por um hostd real (`UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::github_app`).

**O manifesto** pede o mínimo que o crew usa: Contents, Pull requests e Issues com escrita; Checks, Actions, Commit statuses e Metadata só leitura (um app criado antes de `statuses` ser pedido continua funcionando: o token pede só o que o app tem, e `ci_passed` então lê apenas as check runs). Eventos: comentários de issue, issues, pull requests, comentários de revisão, check runs, workflow runs e releases. `public: false` (o app pertence a este servidor). O webhook fica desligado (`active: false`, com a página do projeto como URL obrigatória), a menos que o crew tenha uma URL pública ([Webhooks](#webhooks)); aí ele fica ligado e envia para `<public_url>/github/webhook`. **Workflows é opcional** (`workflows: true` acrescenta `workflows: write`): editar `.github/workflows` exige essa permissão à parte.

**Onde a chave fica.** `<crew dir>/github-app.json`, só do dono (0600), gravado de forma atômica pelo hostd: id do app, client id, slug, chave privada e segredo do webhook. Nunca o `secrets.json` (que é do crewmate), nunca uma variável de ambiente, nunca uma resposta, nunca o log de auditoria. O desktop só carrega o código de uso único. O client secret do GitHub não é guardado.

**Tokens.** O hostd assina o JWT do app (RS256 com `ring`; `iss` é o **client id**, `iat` 60 s no passado, `exp` 9 minutos à frente) e acha a instalação de um repositório (`GET /repos/{owner}/{repo}/installation`; um acerto vale por 10 minutos, uma falha por um). Ele gera um token de instalação por repositório (`repositories: [repo]`, só as permissões mínimas que o app tem) e o mantém só na memória até **5 minutos antes de expirar**. Tokens nunca vão para o disco; a auditoria registra `github_token_minted {repo, expires_at}`, `github_app_created {slug, owner}`, `github_app_removed` e `github_app_fallback {repo, via: "gh"}` uma vez por repositório que nenhuma instalação cobre.

**Quem responde.** Os gatilhos do GitHub, o comentário de progresso, a busca do PR e as guardas passam todos por uma única `GithubApi` (`crew/github/app/api.rs`): um repositório que uma instalação cobre é respondido com o token dela (o login do próprio crew passa a ser `<slug>[bot]`, então os comentários dele nunca iniciam uma tarefa), qualquer outro cai para o `gh`, e um repositório fora de todas as instalações sem login do `gh` falha com a mensagem do próprio `gh`. Se não der para pedir um token ao GitHub, a chamada falha: a identidade nunca é trocada em silêncio para o login do `gh`.

**Git de um crewmate.** O ambiente do agente não leva token. Leva entradas `GIT_CONFIG_*` que fazem o git consultar um credential helper, `atlas crew git-credential`, e `GIT_AUTHOR_*` / `GIT_COMMITTER_*` com o bot (`<slug>[bot]`, `<id>+<slug>[bot]@users.noreply.github.com`). A cada operação que precisa de senha para `https://github.com` o helper pergunta ao hostd pelo endpoint de hook do próprio crewmate (`POST /crew/<id>/git_credential`, aberto só ao token daquele crewmate e só a partir de uma tarefa dele), e o hostd responde `username=x-access-token` com um token do repositório que o git citou. O helper não guarda nada, então um crewmate nunca segura um token além de uma operação, e um push uma hora depois do início da tarefa continua funcionando. Ele só responde `github.com` por https. Um crewmate com um segredo `GITHUB_TOKEN` próprio fica com ele. Um crewmate que é seu próprio usuário Linux nunca recebe o login do `gh` do usuário do crew como segundo helper.

**`gh` em um crewmate.** Um `gh` fica em primeiro no `PATH` do crewmate: um link para o binário `atlas` (`<crew dir>/shims/gh`, colocado no começo do `PATH` de um crewmate que não é o próprio usuário Linux; o `atlas crew install` cria o link no diretório de engines do spawn helper para os demais, então rode-o de novo em um servidor existente). Executado como `gh`, o `atlas` descobre o repositório que o comando usa (`-R`/`--repo`, `GH_REPO`, o `repos/<owner>/<repo>` de um caminho de `gh api`, ou o `origin` do diretório atual nos comandos que agem sobre um repositório), pede ao hostd um token para ele pela mesma rota de hook do helper do git, e roda o `gh` de verdade com `GH_TOKEN` definido só naquele processo filho. O token não fica no ambiente do crewmate nem em disco. Ele roda o `gh` de verdade sem mexer em nada quando não há app, quando nenhuma instalação cobre o repositório, para um comando que não nomeia repositório (`gh auth status`, `gh api user`, `gh api graphql`), para outro host (`GH_HOST`) e quando o crewmate já tem um `GH_TOKEN` ou `GITHUB_TOKEN` próprio.

**Autoria.** Uma tarefa iniciada por um evento do GitHub registra quem o provocou (`origin.requester`). O ambiente do agente passa então a levar `ATLAS_CO_AUTHOR` (`<login> <id>+<login>@users.noreply.github.com`, que não é segredo) e `core.hooksPath` apontando para um diretório que o hostd grava (`<crewmate dir>/githooks`, ou `crew-runtime/githooks` quando isolado; o agente não consegue alterá-lo). O hook `commit-msg` dele acrescenta `Co-authored-by: <requester>` a uma mensagem de commit que não o tenha e depois roda o hook do próprio repositório com esse nome; todos os outros hooks do lado do cliente são um despachante que roda os do repositório (em `.git/hooks`, ou no `core.hooksPath` que o repositório define, como o husky faz). `git commit --no-verify` o ignora, como ignora todo hook de commit. O prompt da tarefa só diz que a identidade já está definida e que um hook acrescenta o trailer.

**Limites.** O checkout e o fetch de um crewmate isolado usam um token de instalação só naquele processo do git (no ambiente limpo do spawn helper), e uma tarefa dessas não espera pelo login do `gh` quando o app cobre o projeto. Um crewmate que não é isolado tem o checkout feito pelo git do próprio hostd, que ainda usa o login do `gh` para clonar. O link do `gh` no diretório de engines é o que um crewmate isolado executa; um servidor instalado antes dele precisa de `atlas crew install` de novo.

### Webhooks

Por padrão, uma automação do GitHub consulta o repositório a cada 2 minutos. Quando o GitHub consegue alcançar o servidor do crew, o webhook do App entrega cada evento na hora. A consulta continua sendo o padrão: os webhooks só ligam quando você dá ao crew uma **URL pública**.

**A URL pública é sua, não do Atlas.** O servidor de hooks escuta só em loopback, e o Atlas nunca o expõe. Coloque a sua própria frente HTTPS na frente dele e encaminhe `POST <public_url>/github/webhook` para `http://127.0.0.1:47631/github/webhook` no servidor (a porta de hooks, veja o [Modelo de segurança](#modelo-de-segurança)): um proxy reverso que você já usa (Caddy, nginx), um Cloudflare Tunnel ou o Tailscale Funnel. Depois configure, como dono: `crew_settings_set {public_url: "https://crew.example.com"}` (vazio desliga os webhooks). Ela precisa ser `https://`, com host e sem credenciais, query ou fragmento, com até 200 caracteres: os payloads do GitHub atravessam a internet. Em seguida o hostd aponta o webhook do App para ela (`PATCH /app/hook/config`, com um segredo que ele cria quando o app não tem um) e `crew_github_app_status` mostra `webhook.synced`.

**Não use em produção:** smee.io (um terceiro vê cada payload) e `gh webhook forward` (uma ferramenta de desenvolvimento, presa ao seu login).

**O que uma entrega atravessa**, cada passo antes do próximo:
1. A assinatura: `X-Hub-Signature-256` precisa ser `sha256=` + o HMAC-SHA256 em hex do corpo **cru** com o segredo do webhook, comparado em tempo constante. Nada é lido, registrado ou consultado antes de ela passar. Uma entrega sem assinatura ou com assinatura errada recebe `401` e uma linha de auditoria `github_webhook_refused {reason, count}` (no máximo uma por motivo a cada minuto, com a contagem desde a anterior). Sem app ou sem segredo, a rota responde `404`.
2. O id da entrega (`X-GitHub-Delivery`) é registrado em `<crew dir>/github-deliveries.jsonl` (no disco antes de qualquer trabalho, para um restart não esquecê-los; o arquivo é cortado para a metade mais nova quando passa de 256 KiB). Uma repetição recebe `200` e não faz nada (`github_webhook_duplicate`).
3. O hostd responde `202` na hora e faz o trabalho numa tarefa própria: o GitHub conta como falha uma resposta que demora mais de 10 s e não a reenvia. Com o crew pausado ele responde `503` e não registra nada, para o GitHub mostrar a falha.

**Mesmo evento, mesma tarefa.** Uma entrega passa por `decide`, a mesma função da consulta, então ela inicia exatamente a tarefa que a consulta iniciaria. O `author_association` do payload responde à checagem de autor (sem consulta REST); autores sem permissão de escrita são ignorados, a menos que a automação permita, como na consulta.

**A consulta passa o bastão por repositório.** Um repositório só deixa de ser consultado quando o webhook o cobre: uma instalação cobre o repositório e já entregou pelo menos um evento com assinatura correta. Os outros repositórios continuam sendo consultados. Se as entregas falharem por 30 minutos, o hook é marcado como falhando e todos os repositórios voltam a ser consultados até chegar uma entrega assinada; a consulta que assume pula o que o webhook já tratou. Estado: `<crew dir>/github-webhook.json` (sem nenhum segredo).

**Entregas perdidas** são reconciliadas a cada 5 minutos: o hostd lê `GET /app/hook/deliveries` e reenvia as que falharam nos últimos 3 dias (no máximo 20 por passada, 5 tentativas cada, com espera a partir de 5 minutos). Uma entrega que falhou num período que a consulta cobriu não é reenviada, então nada dispara duas vezes.

O segredo do webhook fica em `github-app.json`, junto da chave privada (0600), e em nenhum outro lugar: nunca numa resposta, numa linha de log ou numa entrada de auditoria.

### GitHub: entrada e saída

Um crewmate pode receber trabalho do GitHub e responder lá, como o app do Claude no GitHub faz, a partir do seu próprio servidor. Tudo passa pelo `gh` como o usuário do crew, com o login acima, ou pelo [GitHub App](#github-app) nos repositórios que ele cobre; nada é enviado à CodeAtlas.

**Como configurar.** Faça o login do `gh` (acima), depois adicione uma automação de GitHub ao crewmate (Configurações → Automações → GitHub, ou `crewmate_triggers_set`) com o repositório e os eventos que você quer:

```json
{"id": "gh", "enabled": true, "prompt": "Handle this: {{event}}",
 "kind": {"type": "github", "repo": "owner/repo",
          "events": ["mention", "issue_assigned", "pr_review_comment", "ci_failed"],
          "handle": "nami", "assignee": "nami-bot", "authors": ["owner", "member", "collaborator"]}}
```

O crew consulta os eventos do repositório a cada 2 minutos, então um comentário inicia uma tarefa em cerca de 2 minutos.

| Evento | Inicia uma tarefa quando | O prompt leva |
|---|---|---|
| `mention` | `@<handle>` aparece em um comentário de issue ou PR, ou no corpo de uma issue aberta ou editada. O `handle` padrão é o nome do crewmate como slug (`Code Reviewer` → `code-reviewer`); a correspondência é de palavra inteira e ignora maiúsculas (`@namibia` e `a@nami.com` não correspondem) | o número, o título e o corpo da issue ou do PR, e o comentário |
| `issue_assigned` | uma issue é atribuída a `assignee` (um login do GitHub, obrigatório para este evento) | o número, o título e o corpo da issue |
| `pr_review_comment` | alguém comenta no diff de um PR | o PR, o arquivo, a linha e o comentário; a tarefa trabalha na branch desse PR |
| `ci_failed` | uma check run falha | a check, a branch e o PR dela, e o fim do log do job que falhou (`gh run view --log-failed`, no máximo 200 linhas e 32 KiB; sem o log a falha ainda é reportada) |
| `ci_passed` | todas as check runs do último commit de um PR terminaram com `success`, `neutral` ou `skipped` (e o status combinado do commit, quando há statuses, é `success`, e toda check que a branch base exige por proteção de branch ou ruleset já rodou). **Uma vez por último commit**: a chave `ci_passed:<repo>:<sha>` é reivindicada em `<id da automação>_seen.jsonl` antes de a tarefa começar, então a última de três checks inicia uma tarefa e um re-run no mesmo commit não inicia nenhuma; um novo push é um novo commit | o número do PR, o título, a branch, a base, o sha do commit e quantas checks rodaram contra quantas foram puladas (um commit cujas checks foram todas puladas diz isso; um commit sem nenhuma check não "passou"); a tarefa trabalha na branch desse PR, como `ci_failed` |
| `pr_synchronize` | commits são enviados a um PR aberto; os pushes do próprio crew são ignorados | o mesmo de `ci_passed`, com o novo sha do último commit |

`pr_opened` e `pr_review_requested` carregam a mesma origem estruturada (`number`, `branch`, `base`) e `issue_opened` o número da issue, então o comentário de progresso vai para esse PR ou issue; `pr_opened` também trabalha na branch do PR (um pedido de review não: quem revisa lê). Um PR de fork não tem `branch`, pois a branch dele não está no checkout do crew. `release` não mudou.

**Com GitHub App (webhook) ou sem (poll).** Com o [GitHub App](#github-app) cobrindo o repo, `ci_passed` é uma entrega `check_run` que terminou bem (o crew então lê do GitHub as check runs, o status e as checks exigidas do commit) e `pr_synchronize` é uma entrega `pull_request` `synchronize`: as duas iniciam na hora. Sem app (só o login do `gh`) o feed de eventos não lista nenhuma das duas, então o poll faz: `pr_synchronize` a partir do `PushEvent` do feed para uma branch que tem um PR aberto cujo último commit é o enviado (um push para branch sem PR, uma branch recém-criada ou apagada e o push que abriu o PR não iniciam nada), e `ci_passed` lendo as check runs dos últimos commits dos PRs abertos do repo. Essa leitura é limitada: os 10 PRs abertos atualizados mais recentemente cujo autor a automação aceita e cujo commit ainda não foi reivindicado, no máximo 1 + 2 chamadas por PR e 2 por branch base a cada poll (um commit já reivindicado não custa nenhuma), então o atraso é de até o poll de 2 minutos depois da última check. Ao adicionar a automação, os commits que já estão verdes são reivindicados, e só o que passar daí em diante inicia uma tarefa.

**O que ele publica.** Quando a tarefa inicia, o crewmate comenta "Working on it." na issue ou no PR onde foi chamado, depois **edita esse mesmo comentário**: uma checklist dos passos que o agente reporta (no máximo uma edição a cada 30 segundos, os últimos 15 passos, sem links, imagens nem menções com `@`) e, no fim, o resultado, o link do PR que ele abriu (encontrado com `gh pr list --head <branch>`, para a branch para a qual o agente foi ou a branch do próprio PR), ou o erro se a tarefa falhou ou foi cancelada. Uma tarefa cujo comentário não pode ser publicado (GitHub fora do ar, sem permissão) roda mesmo assim; o relato é feito na medida do possível. Todo comentário começa com um marcador oculto (`<!-- atlas-crew -->`) para nunca iniciar uma tarefa sozinho. Uma falha de CI em uma branch sem PR não tem onde responder, então não publica nada.

**De onde veio uma tarefa.** A tarefa registra isso como campos estruturados, `origin: {repo, kind, number, comment_id, branch, base, reply_comment_id}` (`kind`: `mention`, `issue_assigned`, `ci_failed`, `pr_review_comment`, `pr_opened`, `pr_review_requested`, `issue_opened`, `ci_passed`, `pr_synchronize`), em `crewmate_tasks`; nada é extraído de volta do prompt.

**Segurança.**

- O texto de uma issue, de um comentário, de um comentário de review ou de um log é escrito por outras pessoas. Ele chega ao agente só dentro do bloco de conteúdo não confiável ([Automações](#automações)), depois das instruções.
- **`authors` vale para todo mundo cujo texto chega ao prompt:** o autor da issue ou do PR *e* quem comenta. A menção de um collaborator na issue de um estranho não faz nada. O padrão é `["owner", "member", "collaborator"]`.
- O feed de eventos do GitHub não traz `author_association`, então o hostd pergunta ao GitHub pela issue, pelo PR ou pelo comentário. Se essa consulta falha, o evento não é decidido nem marcado como visto: é perguntado de novo na próxima consulta, nunca permitido.
- A branch de uma tarefa de correção de CI, de comentário de review, de PR novo, de `ci_passed` ou de `pr_synchronize` entra nas instruções ("check out this branch, push there") só quando é um nome de ref git simples (letras, dígitos, `.`, `_`, `/`, `-`); qualquer outro nome fica no bloco não confiável.
- Uma tarefa do GitHub roda com `approval: ask` mesmo em um crewmate `auto`, a menos que a automação defina `allow_auto: true`. Defina só em repositórios onde estranhos não conseguem comentar.
- Os comentários do próprio crew nunca iniciam uma tarefa, pelo login `gh` dele e pelo marcador. O mesmo evento, ou o mesmo comentário visto de novo, nunca inicia uma segunda tarefa (`<crewmate dir>/<automation id>_seen.jsonl`).
- Uma automação nova do GitHub começa no topo do feed: os eventos que o GitHub ainda lista quando ela é criada são marcados como vistos e não iniciam nada (o arquivo seen é criado nesse momento).
- Um evento é gravado no arquivo seen antes de a tarefa ser criada. Se esse arquivo não pode ser gravado, nada dispara e a automação não é consultada de novo por 15 minutos, então um disco sem permissão de escrita nunca repete uma tarefa a cada 2 minutos.
- Um crew pausado ([Pausar e retomar](#pausar-e-retomar)) não consulta o GitHub.

## Telegram

Um bot do Telegram por crew server; todo chat vinculado vê todos os crewmates dele.

1. Crie um bot do Telegram com o [@BotFather](https://t.me/BotFather) e copie o token.
2. No Atlas Desktop, em **Configurações → Atlas Crew**, no servidor (ele precisa estar online), cole o token em **Telegram** e clique em **Salvar** (`crew_telegram_set`). O token é somente de escrita: a linha mostra só se há um token definido e quantos chats estão vinculados (`crew_telegram_status`).
3. Clique em **Vincular chat** para gerar um código de 6 dígitos válido por 10 minutos (`crew_telegram_link`) e envie ao seu bot `/start <code>` no Telegram. Repita para cada chat. **Bloqueio:** o quinto código errado (de qualquer chat) invalida o código ativo, e até o certo passa a ser recusado; clique em **Vincular chat** de novo para gerar outro. Quatro erros de digitação não bloqueiam.
4. **Remover** apaga o token; os chats vinculados deixam de receber mensagens.

Os chats vinculados recebem os resultados das tarefas (truncados em 4000 caracteres) e os pedidos de aprovação como botões Permitir / Negar. O bot responde no idioma de exibição da máquina que roda o crew server, inglês ou português do Brasil (`atlas config lang` nela mostra e define o idioma, e a próxima mensagem já o segue). Só as palavras do próprio Atlas são traduzidas: o que um crewmate escreveu (um resultado, um erro), os motivos das barreiras, os nomes das ferramentas e os comandos que você digita (`/task`, `/mode`) ficam como estão. As respostas que o hostd publica no GitHub ficam em inglês, porque o repositório inteiro as lê. Comandos:

| Comando | O que faz |
|---|---|
| `/crew` | lista os crewmates e seus agentes |
| `/mode` | lista o [modo de permissão](#modos-de-permissão) de cada crewmate; `/mode [<nome do crewmate>] <ask\|edits\|bypass>` troca o de um (o único crewmate, quando nenhum é nomeado). Só chats vinculados recebem resposta, e a troca é auditada com `telegram:<chat id>` como dispositivo |
| `/task <crewmate name> <text>` | enfileira uma tarefa |
| `/ui <message>` | a mesma mensagem para uma [tarefa de UI](#tarefas-de-ui-e-prova): `/ui /task <name> <text>`, ou `/ui <text>` para um único crewmate; também vale no início da legenda de uma foto |
| texto simples | vai para o único crewmate quando existe exatamente um |
| uma foto | vira uma tarefa com a imagem: a legenda é o prompt (`/task <name> <text>` escolhe o crewmate; sem isso, o único crewmate assume a tarefa; sem legenda: "Look at the attached image."). O maior tamanho da foto no Telegram é baixado pela Bot API (`getFile`), um arquivo acima de 5 MiB é recusado sem ser baixado, e o chat recebe o motivo da recusa. Veja [Imagens nas tarefas](#imagens-nas-tarefas) |
| uma mensagem de voz | só de um chat vinculado: transcrita no crew server e devolvida com os botões **Send as task**, **Edit** e **Cancel**; nada entra na fila antes de Send. Veja [Ditado](#ditado). Enquanto um pedido de permissão ou um card de escolha desse crewmate espera, a mensagem o responde, pelas [regras de resposta por voz](#respostas-por-voz-aos-cards) |

O Telegram vê o token do seu bot e as mensagens acima. Nada vai para a CodeAtlas.

## Ditado

Fale com um crewmate em vez de digitar. Um microfone no campo de mensagem do Atlas Desktop e do Atlas Mobile, e mensagens de voz no Telegram, colocam o que você disse **no campo de mensagem** (ou, no Telegram, em uma mensagem com botões). **Nada chega a um agente até você apertar Enviar**: o ditado só preenche o rascunho, e Esc (Desktop) ou o X (Mobile) restaura o que você tinha. Uma tarefa ditada avisa o agente uma vez: "This request was dictated by voice; expect homophones in identifiers and file names." (`crewmate_task {dictated: true}`); essa linha nunca aparece como palavras suas.

### Onde a fala é reconhecida

| Onde | Engine | Áudio |
|---|---|---|
| Atlas Desktop e Telegram | **whisper.cpp no crew server**, como usuário crew | vai para o seu crew server e para mais nenhum lugar; apagado quando o texto é gerado |
| Atlas Mobile | o reconhecedor do próprio celular, no aparelho | nunca é enviado ao hostd. O reconhecedor do sistema, que pode enviar áudio a um servidor, só é usado se você optar, e aparece identificado como tal |
| Opcional | **seu próprio endpoint compatível com OpenAI** (`POST <base_url>/audio/transcriptions`) com uma chave dos segredos do crew | vai para o host que você nomeou, e os apps avisam: o rótulo do engine sempre o nomeia |

A Web Speech API não é usada (o WebKitGTK não tem, a do WebView2 usa uma nuvem da Microsoft, a do WKWebView é parcial); por isso o desktop captura o áudio nativamente e o crew server reconhece.

**O engine em uso é sempre mostrado** ao lado do microfone (`crew_voice_status` dá o `label`, por exemplo `whisper.cpp (small)`), e cada transcrição diz qual engine a fez. **Um engine que falha é um erro, nunca uma troca silenciosa**: o hostd responde `crew.voice.engine_failed` com o nome do engine e as palavras dele, e não tenta o outro engine, porque quem escolheu "nas minhas máquinas" nunca deve descobrir que o áudio foi para uma nuvem.

### Ligar

A voz fica **desligada** até o dono ligá-la. São duas coisas: o engine no servidor e a chave geral do crew.

```bash
# o engine: compila o whisper.cpp no servidor (alguns minutos) e baixa o modelo
atlas crew voice install me@my-server            # modelo small (padrão); --model base é menor e mais rápido
# ou ao instalar um servidor
atlas crew install me@my-server --voice
```

Depois ligue a chave no Atlas Desktop (**Configurações → Atlas Crew**, no servidor) ou com `crew_voice_set {enabled: true}` (só o dono: Desktop, a CLI e o chat do Telegram vinculado do dono; um celular ou o processo de um crewmate recebe `crew.voice.forbidden`). Com a chave desligada toda transcrição é recusada com `crew.voice.off`; sem engine, `crew.voice.not_installed`. `crew_voice_set {engine}` escolhe `{"kind": "whisper_cpp", "model": "base"|"small"}` ou `{"kind": "openai_compatible", "base_url": "https://…", "model": "whisper-1", "key_secret": "<nome do segredo>"}`. A chave é lida pelo nome nos segredos do crew (`crewmate_secret_set`); ela nunca aparece em uma resposta, no `crew.json` nem na auditoria, e o texto de erro do provedor nunca é mostrado (ele pode repetir a chave). `http://` só é aceito para `127.0.0.1`, `localhost` ou `::1`, então a chave nunca atravessa uma rede em texto claro.

### Como o whisper.cpp é instalado

O whisper.cpp não publica binários para Linux, e `curl | sh` não é opção; então `atlas crew voice install` **compila no seu servidor a versão fixada do código-fonte**. As alternativas eram um binário pronto de terceiros (sem nada contra o que verificá-lo) e um pacote da distro (antigo e ausente em várias); compilar de um tarball conferido por hash é o único caminho em que cada byte é verificável e o resultado combina com a CPU do servidor.

- **Fixado e verificado.** O código-fonte (`WHISPER_SOURCE_URL`, versão 1.9.5) e cada modelo (`ggml-small.bin`, `ggml-base.bin`, baixados em um commit fixo de `ggerganov/whisper.cpp` no Hugging Face) têm um sha256 compilado no atlas (`atlas_host::crew::voice`). O `sha256sum -c` roda antes de qualquer coisa ser descompactada, movida ou executada; uma divergência apaga o arquivo e interrompe a instalação. Os downloads são só https (também nos redirecionamentos, TLS 1.2 ou mais novo). Mudar de versão é editar essas constantes.
- **O usuário crew faz tudo, menos um comando.** Download, descompactação, build com `cmake` (estático, só o `whisper-cli`, no máximo 4 jobs) e o download do modelo rodam como usuário crew; o código do whisper.cpp nunca roda como root. O root roda só `apt-get install -y --no-install-recommends` de nomes de uma lista fixa (`cmake`, `g++`, `make`, `ffmpeg`), e só para o que falta. Um host sem `apt-get` recebe a lista das ferramentas a instalar à mão.
- **Layout.** No diretório do hostd, `<crew home>/.atlas/voice/`: `bin/whisper-cli`, `models/ggml-<nome>.bin`, `VERSION` (a versão de que o binário foi compilado). A instalação é idempotente: um binário da versão fixada e um modelo cujo checksum confere são mantidos; uma versão nova recompila.
- **Multilíngue.** Os dois modelos são os multilíngues, então inglês e português funcionam (`language`: `en`, `pt` ou `auto`). `small` (cerca de 470 MB em disco) é o padrão; `base` (cerca de 140 MB) é mais rápido e mais impreciso. Uma transcrição roda por vez, com prazo de 15 minutos.
- **ffmpeg** só serve para transformar uma mensagem de voz do Telegram (Opus em Ogg) no áudio de 16 kHz que o engine lê.

### O áudio e o limite de 5 minutos

O formato é fixo: um arquivo WAV de **16 kHz, mono, PCM de 16 bits com sinal**, enviado em partes de até 512 KiB (`crewmate_voice_put`), a primeira com um cabeçalho canônico de 44 bytes. Um gravador que ainda grava escreve `0xFFFFFFFF` nos tamanhos; o hostd mede o áudio pelos bytes que recebeu, nunca pelo cabeçalho.

- **No máximo 300 segundos** nesse formato (9.600.000 bytes de PCM). Uma parte que passaria do limite é recusada com `crew.voice.too_long` e o envio mantém o que já tem, então **chegar ao limite ainda transcreve o que foi dito e não descarta nada**. Qualquer coisa fora do formato declarado é `crew.voice.bad_audio` e é removida.
- **Apagado após o uso.** Uma transcrição final apaga o áudio aconteça o que acontecer: o texto, uma falha do engine ou um cliente que sumiu. Um envio que ninguém terminou é apagado após **10 minutos** sem uma parte, e cada início do crew server remove o que uma queda deixou. No máximo 4 ditados inacabados por vez. O áudio nunca é copiado para o diretório de um crewmate, nunca vai para log, nunca vai para a auditoria.
- **Texto parcial.** `crewmate_transcribe {partial: true}` transcreve os últimos 30 segundos até agora, para a prévia esmaecida ao vivo, e deixa o envio aberto; é no melhor esforço e é pulado enquanto o engine está ocupado. Sem `partial` o envio precisa estar completo (`last: true`) e é consumido.

### Vocabulário de código

- **Dicas** vão ao engine como o prompt inicial dele, são automáticas e curtas (no máximo 400 caracteres): o nome do repositório e a branch do projeto, os nomes dos crewmates, e os arquivos e símbolos da tarefa mais recente **deste crewmate**. O texto de tarefa de outro crewmate nunca é usado: só o nome dele, que você fala em voz alta, é uma dica.
- **Substituições** são uma tabela aplicada depois da transcrição, determinística e só por palavras inteiras, nunca dentro de uma URL: "src slash main dot rs" vira `src/main.rs`, "foo underscore bar" vira `foo_bar`. Os padrões cobrem inglês (slash, backslash, dot, underscore, dash, hyphen, colon, double colon, semicolon, at sign) e português (barra, barra invertida, ponto, underline, sublinhado, traço, hífen, dois pontos, ponto e vírgula, arroba); a frase mais longa vence. `crew_voice_set {replacements: [{say, write, lang}]}` acrescenta linhas suas (`lang` é `en`, `pt` ou `any`; uma linha com as mesmas palavras e o mesmo idioma substitui a padrão) e `crew_voice_status` devolve a tabela efetiva. `raw` em uma resposta é o texto antes da tabela, `text` depois dela.

### Mensagens de voz no Telegram

Uma mensagem de voz de um chat vinculado é transcrita pelo engine do crew e devolvida como texto, com o nome do engine e três botões. **Send as task** enfileira uma tarefa (marcada como ditada), **Edit** pede o texto corrigido na sua próxima mensagem e o devolve de novo (ele nunca é enviado sozinho), **Cancel** descarta. Uma mensagem de qualquer outro chat é ignorada como qualquer outra; uma de mais de 20 MB (o limite do `getFile` da Bot API) é recusada sem ser baixada; uma de mais de 5 minutos é transcrita até o limite e o eco avisa. Com vários crewmates, coloque a legenda `/task <nome>` na mensagem. O eco espera na memória por uma hora; um toque depois de um reinício diz que ele não espera mais. O arquivo de áudio é apagado antes de o eco ser enviado.

### Privacidade

Com o whisper.cpp o áudio vai do seu dispositivo para o **seu crew server** e é apagado lá assim que o texto existe; nada vai para a CodeAtlas nem para terceiros. Com um endpoint hospedado ele vai para esse host, sob os termos desse provedor: os apps mostram o rótulo ao lado do microfone e o `crew_voice_status` o nomeia. No Telegram, a própria mensagem de voz passa pelos servidores do Telegram antes de chegar ao crew server, como qualquer mensagem que você envia lá.

## Respostas faladas e respostas por voz

Uso de mãos livres, pelo celular: ouvir a resposta curta de um crewmate e responder aos cards dele por voz onde isso é seguro. A leitura em voz alta acontece **no aparelho** (a voz e a velocidade do sistema, no idioma da resposta); reconhecer o que você diz é o [ditado](#ditado). O hostd é dono das regras que decidem o que uma resposta falada pode fazer, uma vez só, então nenhum cliente consegue enfraquecê-las.

### Respostas faladas

Desligadas por padrão. Um botão por aparelho, no chat de um crewmate, liga a leitura em voz alta das respostas dele; ligar também define `spoken_replies: true` nesse crewmate (`crewmate_update {id, spoken_replies}`, visível em `crewmate_list`), para que o agente dele escreva resumos. Desligar em um aparelho não limpa a flag: ela fica até você desligar nas configurações do crewmate.

- **Enquanto a flag está ligada**, o hostd acrescenta uma linha às instruções do turno: terminar a resposta com `spoken: <uma ou duas frases curtas para ouvir, sem código, sem caminhos, sem markdown>`.
- **Toda tarefa concluída tem `spoken`** (uma string, em `crewmate_tasks` e nos pushes de tarefa), calculada pelo hostd. A última linha `spoken:` do agente (em qualquer caixa, no início de uma linha, com no máximo 300 caracteres) é o resumo, e ela é **removida de toda cópia visível** da resposta: `result`, `reply`, `reply_full`, o Telegram e o comentário do GitHub. Sem ela, `spoken` são as primeiras frases da resposta visível, até 300 caracteres, sem blocos de código, código inline, URLs, marcas de markdown e caminhos de arquivo. Uma resposta que é só código dá `""`: nada é lido.
- A resposta completa sempre continua como texto.

### Respostas por voz aos cards

`agent_approve_voice {pane, req, transcript, lang?}` responde a um pedido de permissão e `crewmate_action_answer_voice {id, task, transcript, lang?}` a um card de escolha. O cliente envia **só o que foi ouvido** (`lang` é `en`, `pt` ou ausente para as duas tabelas); o hostd decide o que isso significa e responde `{verdict, choice?, comment?, reason?}`:

| `verdict` | Significado |
|---|---|
| `allow`, `deny` | decidido, como um toque decidiria (um allow vale **uma vez**, nunca para a tarefa) |
| `choice` | o card foi respondido com `choice`, o texto da opção como o card o tem |
| `comment` | nada foi decidido; `comment` é a transcrição, para o cliente oferecer como comentário a confirmar com um toque |
| `needs_tap` | nada foi decidido; `reason` é `bypass`, `rail`, `destructive`, `untrusted`, ou `null` para um card que não é de escolha |
| `unclear` | nada a ouvir, ou nenhuma opção bateu |

- **Aprovações só aceitam frases exatas.** Depois de tirar espaços, passar para minúsculas, desconsiderar acentos e remover a pontuação final: `allow`, `approve`, `yes allow` / `deny`, `reject`, `no deny`; em português `permitir`, `permite`, `aprovar`, `aprova` / `negar`, `nega`, `recusar`, `recusa`. Qualquer outra coisa, mesmo que contenha uma dessas palavras (`allow but only this file`, `don't allow`, `allow allow`, `não permitir`, `permitir nesta tarefa`), é um `comment`. "Allow, but only once" não é uma aprovação: é oferecida como comentário, e só um toque decide.
- **Algumas aprovações sempre precisam de um toque na tela**, porque são as que você precisa ver: qualquer pedido de um crewmate em **Bypass**; um pedido retido por um **rail** (um caminho protegido, ou uma tarefa iniciada pelo GitHub ou por um webhook); um comando **destrutivo** (`approval::destructive`, baseado em palavras como os rails: `rm -r`/`-rf`, `git push --force`/`-f`/`--force-with-lease`, `git reset --hard`, `git clean -f`, `git branch -D`, `DROP TABLE|DATABASE`, `TRUNCATE`, `mkfs`, `dd of=`, `chmod -R 777`, um redirecionamento para `/dev/sd*`; ele também lê cada string da chamada e um comando dado como lista). Cada recusa é auditada como `approval_voice_refused {reason, transcript, device}`. **Negar por voz é sempre permitido** (negar é seguro), exceto de uma fonte não confiável.
- **Cards de escolha** são respondidos por uma palavra de número ou dígito (`1`, `one`, `um`, `first`, `primeira`), um ordinal (`the second`, `a segunda`) ou o rótulo da opção (sem diferenciar caixa e acentos, o rótulo inteiro ou um prefixo único de pelo menos 3 caracteres). Palavras ambíguas (um rótulo que também é o número de outra opção, dois rótulos com o mesmo prefixo, dois números) são `unclear`: o hostd nunca adivinha. Segredos, logins, recusas, provas e automações são `needs_tap`.
- **Fontes não confiáveis não respondem nada.** Uma transcrição de um chat do Telegram que não é o chat vinculado do dono, ou do processo de um crewmate, é `needs_tap` com `untrusted`. Os clientes do dono (Desktop, um celular com o escopo `approve` para pedidos e `act` para cards) são confiáveis.
- Uma resposta por voz decidida é auditada como um toque, mais `via: "voice"` e a transcrição (no máximo 200 caracteres): `approval_decision` para um pedido, `card_answered` para uma escolha.
- **Telegram:** uma mensagem de voz do chat do dono, enquanto um pedido ou um card de escolha desse crewmate espera, passa pelas mesmas funções e nunca vira tarefa; o chat é informado do que foi decidido, ou do motivo de nada ter sido. Com vários crewmates, ele escolhe o que está esperando (uma legenda `/task <nome>` nomeia um); com mais de uma coisa esperando, pede que você responda no card.

## Notificações push

Quando uma tarefa termina ou falha, ou um crewmate precisa de uma decisão sua, o crew server envia um push para o seu celular (quem ouve o quê é a [política de notificações](#política-de-notificações)).

- **Ainda não está ativo:** o relay de push não foi publicado e o app é compilado sem Firebase, então nenhum celular recebe push hoje; o código abaixo é o que roda quando eles existirem (estado e passos para ativar: [Atlas Mobile → Notificações push](mobile.md#notificações-push)).
- Depois do pareamento, com um build que tem a configuração de push, o registro é automático: o app obtém do relay um **grant** para o seu token FCM (`POST /v1/register`) e registra `{token, grant}` em cada crew server (`push_register`, `push_unregister`). Isso acontece a cada abertura e conexão e sempre que o FCM renova o token.
- O relay em `push.codeatlas.com.br` recebe o token, o grant e o tipo do evento (`task_done`, `task_failed`, `needs_you`, `budget` ou `digest`), nunca o conteúdo: sem título, sem prompt, sem resposta, sem pane. Um crewmate envia um tipo de push no máximo a cada 30 segundos. Até o relay ser atualizado para conhecer `task_failed`, `budget` e `digest`, esses pushes são recusados (ele responde 400) e nada mais muda: os celulares continuam registrados e os outros tipos continuam chegando. Celulares conectados naquele momento são ignorados.
- O relay só notifica quem tem o grant do token, então saber um token não basta para enviar um push a um celular. O crew server descarta um token que o relay recusa (`403`) ou que o FCM não tem mais (`410`).
- **Atualização de uma alpha anterior:** um token registrado antes de existirem os grants não tem grant. O crew server o mantém, mas não envia nada para ele; abra o app atualizado uma vez e ele se registra de novo com um grant. Até lá, esse celular não recebe push.
- Para desativar: defina `Environment=ATLAS_PUSH_RELAY=off` na unit e rode `sudo systemctl daemon-reload && sudo systemctl restart atlas-crew`. Ou aponte para um relay próprio (`services/push-relay/`, veja o README dele para `RELAY_GRANT_KEY`); compile o app com `--dart-define=ATLAS_PUSH_RELAY=<url>` para combinar.

## Política de notificações

Tudo o que o crew conta a você passa por um único caminho, `notify(Report)` (`crew/notify`), e a política decide quem ouve. Um relatório tem uma categoria, a tarefa e o crewmate de que trata e se pede uma decisão sua:

| categoria | o que é | canais padrão |
|---|---|---|
| `done` | uma tarefa terminou `done` | Telegram, push |
| `quiet` | uma tarefa terminou `done` sem nada a relatar (`outcome: quiet`) | ninguém |
| `failed` | uma tarefa terminou `failed`; uma chamada de ferramenta foi negada porque ninguém respondeu | Telegram, push |
| `needs_you` | uma decisão: uma chamada de ferramenta esperando aprovação, um card em que a tarefa parou (`choose`, `input`, `provide_secret`, `connect_github`, `sign_in_engine`, `add_trigger`, `refused`, `prove_ui`, `dropped`), uma pergunta de `ask_user` | Telegram, push |
| `budget` | um crewmate esgotou um limite diário ([Orçamentos](#orçamentos)), uma vez por crewmate por dia | Telegram, push |
| `digest` | um resumo periódico | Telegram |

Isso é o que o hostd já fazia, mais duas coisas: **falhas enviam push**, e **cards e perguntas de `ask_user` notificam** (antes não avisavam ninguém, e um crew que trabalha sozinho podia esperar horas por você). Um card que precisa de resposta no app diz isso na mensagem do Telegram; `refused` e `prove_ui` mantêm os botões Aceitar mesmo assim e Tentar novamente.

Além dos canais, para todo relatório:

- **Horário silencioso** retém o que a política lista (padrão `done` e `digest`) e entrega uma mensagem por chave quando ele termina. **Uma decisão nunca é retida**: nem `needs_you`, nem qualquer relatório que peça uma.
- **Duplicatas e rajadas.** O primeiro relatório de uma chave (um crewmate e uma automação, uma tarefa, um pedido ou um card) é avisado na hora e abre uma janela de `window_min` minutos (padrão 1). Os relatórios da mesma chave dentro dela são contados e, quando a janela termina, vem uma mensagem com a contagem: "Nightly: falhou 10 vezes no último minuto". Uma decisão é avisada uma vez por chave e janela e nunca vira contagem.
- **Limite de frequência.** Um crewmate envia no máximo `max_per_window` mensagens por janela (padrão 10). Os relatórios além disso não se perdem: são avisados quando a janela termina, uma mensagem por chave. Decisões não entram no limite.
- **Privacidade do push.** Um push leva o tipo e mais nada, seja qual for o relatório. Um crewmate envia um tipo de push no máximo a cada 30 segundos, e um celular que está conectado naquele momento é ignorado.
- **Idioma.** O que o Telegram mostra vem no idioma da máquina que roda o hostd; as palavras que um agente escreveu (um resultado, um erro, uma pergunta) seguem como estão.

**A política** é a seção `notify` do arquivo de política do crew (`<hostd dir>/crew/policy/crew.json`, ao lado das [regras](#política)); todo campo é opcional e o que falta é o padrão acima:

```json
{
  "version": 1,
  "rules": [],
  "notify": {
    "channels": { "done": ["telegram"], "failed": ["telegram", "push"], "digest": [] },
    "quiet_hours": { "from": "22:00", "to": "07:00", "tz": "America/Sao_Paulo", "hold": ["done", "digest"] },
    "window_min": 1,
    "max_per_window": 10
  }
}
```

| campo | significado |
|---|---|
| `channels` | por categoria, uma lista de `telegram` e `push`; `[]` não avisa ninguém. `needs_you` e `failed` mantêm pelo menos um canal |
| `quiet_hours` | `from` e `to` como `HH:MM` no relógio de `tz` (um nome IANA, UTC se omitido), atravessando a meia-noite quando `from` é depois de `to`; `hold` lista as categorias retidas (padrão `done`, `digest`) e não pode citar `needs_you` |
| `window_min` | a janela de rajada, de 1 a 60 minutos (padrão 1) |
| `max_per_window` | mensagens por crewmate por janela, de 1 a 1000 (padrão 10) |

**Comandos.** `crew_policy_get` responde com a seção como `notify` (`{}` quando o arquivo não tem uma). `crew_policy_set {scope: "crew", rules, notify}` guarda a seção junto com as regras, verificada por inteiro (`hostd.invalid_argument {field: "notify"}` para uma seção inválida e para qualquer escopo que não seja `crew`); omitida, ela continua como está, e `{}` volta ao padrão. A linha de auditoria `config_changed {field: "policy"}` traz `notify_changed`. Exige o cap `crew_notify`; só clientes do dono, como o resto da política.

As notificações de sistema do Atlas Desktop e as do app do celular são desenhadas pelos próprios apps a partir dos eventos de tarefa que recebem; a política acima é o que o crew server envia ao Telegram e ao relay de push.

## Resumos e o relatório de valor

Um **relatório de valor** diz o que o crew fez numa janela de tempo, a partir do que o hostd registrou e de mais nada. Um **resumo** (digest) é esse relatório enviado numa agenda pela [política de notificação](#política-de-notificações) (categoria `digest`). Nenhum dos dois consome um turno de agente: o hostd lê os próprios arquivos.

**Nenhum número que os registros não tenham.** Um número só aparece quando o registro de onde vem o tem com exatidão; senão ele é omitido (nunca `0`), e o relatório nomeia em `not_measured` o que nunca afirma (`time_saved`, `value_usd`: o Atlas nunca multiplica uma contagem por uma estimativa). Um crewmate que roda o agente num terminal não registra uso, então não tem gasto; o codex informa tokens e nenhum custo, então um custo cobre `usd_turns` de `turns`; o estado de um pull request só é conhecido por uma consulta (abaixo). Um arquivo de registro que perdeu as linhas mais antigas diz isso: `basis.<seção>` traz `partial` e `covered_from`, e o resumo imprime "aprovações só a partir de <data>".

**O que há nele** (`crew_value`, `atlas hostd --crew-value`):

| Seção | O que conta | Fonte |
|---|---|---|
| `tasks` | `done`, `quiet`, `failed`, `cancelled` que terminaram na janela; por origem; o que está rodando ou parado agora; as que falharam, com o erro cortado e sem os segredos do crewmate, e um link para a issue ou o pull request do GitHub que responderam | o log de tarefas |
| `needs_you` | o que espera uma pessoa agora, com a idade da mais antiga (o daemon em execução; offline, só os cards parados); como terminaram as chamadas retidas na janela (por você, por uma regra, pelo modo, sem resposta) e a mediana da espera por você | a lista de atenção, `approvals.jsonl` |
| `work` | pull requests que as tarefas abriram, arquivos e linhas alterados, resultados do gate (passou, falhou, não rodou) | o `review` das tarefas |
| `spend` | tokens e o custo que os engines informaram, nos turnos da janela | `usage.jsonl` |
| `elapsed` | do início ao fim das tarefas que terminaram `done` ou `failed` e, para as tarefas cujas esperas foram contadas, quanto disso foi espera por uma pessoa | o log de tarefas |
| `skipped` | inícios que o gate ignorou, por motivo; inícios descartados; paradas por orçamento diário | a auditoria |
| `rows` | as contagens e o gasto de cada crewmate que fez algo | as mesmas |

**Tempo decorrido não é tempo de trabalho.** `elapsed` vai do último início da tarefa até o fim e inclui todas as esperas. Agora uma tarefa também registra `waited_s`: os segundos que esperou por uma pessoa (parada num card, uma chamada de ferramenta retida, uma pergunta `ask_user`), contados onde a tarefa é gravada, então todo caminho que a para ou libera está coberto. `elapsed.waits` os subtrai para as tarefas que o têm; uma tarefa que começou antes disso existir não entra em `waits`, porque "sem espera" e "nunca contada" são coisas diferentes. A espera por uma tarefa delegada não é de uma pessoa e continua no tempo de trabalho.

**Uso da tarefa.** O `usage` de uma tarefa é a soma dos seus turnos (antes era só o último), e toda linha de `usage.jsonl` traz o `task_id` do seu turno. Os orçamentos nunca leram o campo da tarefa (leem os turnos ao terminarem), então nenhum limite foi contado errado; o rodapé da resposta no desktop agora mostra o total da tarefa. Tarefas que terminaram antes mantêm o último turno.

### Resumos

Um resumo fica desligado até você configurar um. `crew_digest_set {digests: [{id, name?, cron, tz?, scope, enabled}], lookup?}` (Desktop: Ajustes → Atlas Crew → Resumo) grava `<dir do hostd>/digests/config.json`, um arquivo próprio (nunca o `crew.json`): `cron` são os cinco campos de uma automação, `tz` a zona IANA em que é lido (UTC se omitida), `scope` é `{kind: "crew"}`, `{kind: "group", id}` ou `{kind: "crewmate", id}` (`team` quando existirem times). Predefinições: diário `0 8 * * *`, semanal `0 8 * * 1`. Até 8 resumos.

- **Os períodos se encaixam.** Um resumo cobre o intervalo entre a ocorrência anterior e esta, então resumos seguidos não deixam lacuna nem se sobrepõem. O primeiro começa quando você o ativa: nenhum histórico é inventado.
- **Um por período.** Cada período é reivindicado em disco (`digests/claims.jsonl`) antes de ser feito: um reinício nunca o repete. Depois de dias parado há **um** resumo, da ocorrência mais recente, sobre no máximo os últimos 7 dias (ele diz "Janela reduzida para 7 dias").
- **Sem nada a dizer, nada enviado.** Uma janela sem tarefa terminada e sem nada esperando por você é registrada (`sent: false, reason: "nothing"`) e não é enviada.
- **A entrega é da política de notificação.** Padrão: só Telegram, retido nas horas de silêncio (`done` e `digest` são retidos por padrão) e entregue quando terminam. Adicione `"digest": ["telegram", "push"]` a `notify.channels` para push; um push leva `{kind: "digest"}` e nada mais. O Telegram fala o idioma do servidor; o texto leva contagens, nomes de crewmates, linhas de erro e links, nunca um prompt, um resultado ou uma resposta.
- **Histórico.** Todo resumo feito fica em `digests/history.jsonl` com o seu relatório (`crew_digest_list`), então o que foi afirmado permanece, aconteça o que acontecer com os logs depois.
- **Estado dos pull requests.** Os pull requests das tarefas são listados como abertos. O que aconteceu com eles é perguntado ao GitHub quando o relatório é feito, pelo **token do GitHub App do crew** e nunca por um login do `gh` (no máximo 25 pull requests, 5 segundos cada): `merged`, `closed`, `open`, ou `unknown` sem `checked_at` quando nenhuma instalação cobre o repositório, o GitHub não respondeu ou o limite foi passado. `lookup: false` desliga a consulta, e o relatório passa a nomear `pr_merged_without_lookup` em `not_measured`.

### Comandos

| Comando | Significado |
|---|---|
| `crew_value {since, until?, scope?, id?, lookup?}` | o relatório de uma janela (até 400 dias) como JSON; cap `crew_value`; escopo Mobile `read` |
| `crew_digest_get {}` | `{digests: [{…, next_fire?, last_period_end?}], lookup, error?}` |
| `crew_digest_set {digests?, lookup?}` | substitui os resumos e/ou a chave; verificado por inteiro (`hostd.invalid_argument` com `field: "digests"`); só clientes do dono, nunca de um celular |
| `crew_digest_list {limit?, before?}` | `{entries: [{id, until, sent, reason?, report}]}`, do mais novo para o mais antigo |

Os quatro são recusados a uma conexão `crewmate:<id>`: um resumo é sobre o trabalho de outros crewmates, e um agente confia no texto que lê. `atlas hostd --crew-value [--since 24h|7d|<unix>] [--until <unix>] [--scope crew|group:<id>|crewmate:<id>] [--no-lookup]` imprime o relatório como um único objeto JSON (o daemon em execução responde; sem ele os arquivos são lidos e `live` é `false`), e `atlas crew value <alvo-ssh> …` o executa num servidor. O escopo `team` é recusado (`hostd.invalid_argument`, `field: "scope"`, `reason: "unsupported"`) até existirem times. Um hostd anterior a isso não informa o cap `crew_value`; o Desktop e o Mobile escondem as telas, e voltar o hostd a uma versão antiga deixa `digests/` intocado e sem leitura.

## Atlas Desktop

Abra o workspace do Atlas Crew com **⌘⇧B** (comando *Atlas Crew*, atalho reconfigurável). Duas visões, alternadas com **⌘⇧C** ou pela barra na borda superior:

- **Chat**: a lista de crewmates (pesquisa, ⌘1…⌘9 para alternar, estado do servidor no rodapé) e a conversa do crewmate selecionado: tarefas, passos ao vivo, cards de aprovação e de ação embutidos, e um campo de mensagem que enfileira enquanto outra tarefa roda. Uma janela de configurações (Geral, Automações, Engine, Memória, Uso, Auditoria) salva cada campo separadamente. Um servidor pausado mostra um banner (**Crew pausado** ou **Pausado: …** com o nome do servidor) sobre o workspace com um botão **Retomar**; o menu do rodapé tem **Pausar tudo** / **Retomar tudo**.
- **Board**: colunas Na fila, Trabalhando, Precisa de você e Concluídas com todos os crewmates, com filtros por crewmate, origem e texto, um intervalo para as concluídas e um clique que abre o chat naquela tarefa.

Configurações → Atlas Crew guarda os crew servers (destino SSH + nome, listados em `~/.atlas/desktop/crew-servers.json`). O desktop acessa cada servidor por SSH e por um túnel `ssh -L` até o `hostd.sock` dele. O servidor já precisa ter rodado `atlas crew install`; o Atlas Desktop pode executar a instalação para você e pede a senha do sudo pelo stdin (nunca pelo argv).

**Servidores que você já tem no `~/.ssh/config`.** A tela de instalação lista esses servidores em um seletor pesquisável acima do endereço SSH (alias e depois `user@host:port` como o `ssh -G` resolve, então os padrões de `Host *` e as regras `Match` contam). Ao escolher um, o endereço é preenchido como `user@alias`, junto com a porta. O que vai no endereço é o alias, não o nome do host, então o `IdentityFile`, o `Port` e o `ProxyJump` dessa entrada continuam valendo para toda chamada ssh ao servidor, como em `ssh <alias>`. As linhas `Include` são seguidas (globs, relativos a `~/.ssh`, no máximo 16 níveis); padrões `Host` com curinga ou negados, blocos `Match` e aliases que não podem ser um endereço SSH (um espaço, um `-` no início, um usuário que contém `@`) não aparecem na lista. A lista é lida quando a tela abre e roda fora da thread da UI: no máximo oito `ssh -G` ao mesmo tempo, 5 s cada, e nenhum deles se conecta. Sem `~/.ssh/config`, com um arquivo ilegível ou sem `ssh` no PATH, aparece só o campo de texto livre.

**Capturas de tela para trabalho de interface.** A tela de instalação tem uma opção que você ativa por conta própria, desligada por padrão: *Capturas de tela para trabalho de interface (Chromium + WebKit)*, com o motivo (as ferramentas `capture`, UI gate e `locate` precisam dela) e o custo (Node.js 20+ no servidor, cerca de 500 MB de downloads). Marcá-la executa `atlas crew install … --browsers` e adiciona uma etapa ao checklist da instalação. Em um servidor existente, Configurações → Atlas Crew tem a mesma linha (*Capturas de tela para trabalho em UI*): o campo **Endereço SSH de administrador** já traz o endereço com que você instalou (`ubuntu@host` ou `ubuntu@host:2222`): a instalação o salvou como `admin` em `~/.atlas/desktop/crew-servers.json` (`{"target": "ubuntu@host", "port": 2222}`, sem `port` para 22). A instalação dos navegadores roda `sudo -u <crew user>`, que o usuário de serviço do crew com o qual o desktop se conecta não consegue fazer, então ela precisa dessa conta. O campo é editável e uma edição confirmada (sair do campo, Enter ou uma verificação que funcionou) é salva de volta; um endereço digitado pela metade nunca substitui um bom. Um servidor adicionado antes de esse endereço ser salvo, ou adicionado à mão, começa vazio e guarda o que você digitar depois de uma verificação que funcionou. O arquivo guarda um endereço como o `Host` de um `~/.ssh/config`, nunca uma senha ou chave. Pressione **Verificar** (`atlas crew browsers status`: instalado, ou uma linha para cada peça que falta) e **Instalar** (`atlas crew browsers install`, a saída vai para um log). Um servidor sem Node.js 20 ou mais novo avisa isso claramente e o **Instalar** fica desativado até você instalar o Node lá. Quando o sudo pede uma senha, a linha a pede e a envia pelo stdin, como na instalação.

## Atlas Mobile

O celular fala só com os Macs pareados; o hostd do Mac repassa os pedidos para os crew servers da lista do desktop. Detalhes e escopos: [Atlas Mobile → Crew no celular](mobile.md#crew-no-celular).

A aba **Crew** lista todos os crewmates de todos os computadores pareados (ponto de estado, última mensagem, hora). Cada crew server tem um botão **Pause all** e, enquanto está pausado, um banner **Crew paused** com **Resume**. Os crewmates que esperam por você aparecem em um card "needs you" no topo das abas Computers e Crew. Um crewmate abre como um chat (balões de prompt e resposta, passos recolhidos, Allow / Deny embutidos, campo de mensagem que enfileira) e uma tela de perfil: função, aprovação, automações, memória (View / Edit), **Audit**, **Usage** e exclusão. O botão de opções na linha de um servidor abre **Crew settings** e **Crew audit** ([Atlas Mobile → Audit, uso, rotinas e configurações do crew](mobile.md#audit-uso-rotinas-e-configurações-do-crew)).

Quando você adiciona um Mac no Atlas Desktop, os celulares recebem um push `mobile_invite` (evento `computer_invite`) e mostram uma tela **Pair**; dispensá-la chama `mobile_invite_dismiss`.

### Apps mais antigos que o crew server

Um celular ou desktop pode ser mais antigo que o crew server com o qual fala, e um servidor mais novo pode mandar um estado de tarefa, um tipo de card, uma origem ou um evento do GitHub, um tipo de gatilho de automação ou um estado de crewmate que o app nunca viu. O app nunca falha por isso e nunca descarta o item: ele continua na lista e diz **Atualize o Atlas para ver isto** onde estaria o texto (a conversa da tarefa, a linha ou o cabeçalho do crewmate, a coluna Needs you do board, o card da ação). Uma automação de um tipo que o app não sabe editar aparece somente leitura: o interruptor e a exclusão funcionam, e **salvar qualquer outra automação a devolve ao servidor exatamente como veio**, então um app antigo nunca a reescreve nem a perde.

### Memória da organização

O `memory.md` continua sendo o rascunho privado de um crewmate. A **memória da organização** (cap `crew_knowledge`, [#699](https://github.com/codeatlasdev/atlas/issues/699), nota de design `docs/architecture/crew-autonomous-organizations/organization-memory.md`) é o que o crew guarda para mais de um crewmate ler: registros curtos, um fato cada, com quem os escreveu. O hostd é o dono deles, em `<dir do hostd>/knowledge/` (0700, arquivos 0600, fora do diretório de qualquer crewmate, então nenhum agente consegue abri-los ou forjá-los): `crew.jsonl`, `team-<id>.jsonl`, `project-<hash>.jsonl`, `crewmate-<id>.jsonl`. Eles nunca ficam em `crew.json`, `crewmate.json` nem nos arquivos de política, e a exportação de um crewmate não leva nenhum.

**Escopos.** Um crewmate está em `crew` (todos), `team` (seu grupo; quem não tem grupo não tem), `project` (seu repositório Git) e `crewmate` (ele mesmo). Ele não lê nem escreve em outro escopo, e pedir um escopo alheio recebe a mesma resposta de um escopo que não existe.

**Quem escreveu.** O servidor MCP `atlas` tem três ferramentas, `knowledge_add {scope, text, confidence?, expires_in_days?}`, `knowledge_search {query?, scope?, limit?}` e `knowledge_retract {id, reason?}` (rotas de hook com os mesmos nomes). O hostd registra o autor pelo token de quem chama e a tarefa pela **pane key** de quem chama (uma tarefa em execução desse crewmate), com a linhagem (`parent`, `depth`) e a contaminação (taint) dessa tarefa, nunca pelos demais argumentos. A pane key é a palavra de quem chama, então a tarefa só é um fato onde as chamadas de hook são amarradas à tarefa que as fez: em um crewmate que não é seu próprio usuário Linux nada impede o agente de nomear qualquer pane, e o token do crewmate é de todas as suas tarefas. A autoria é, portanto, garantida para crewmates que rodam como seu próprio usuário Linux (a instalação do crew server), e a marca de contaminação abaixo é a segunda linha. Um registro tem no máximo 1500 **bytes** de texto (uma recusa, nunca um corte), um escopo guarda 200 registros que os crewmates leem (`crew.knowledge.full`; aprovar um pendente além disso é recusado do mesmo jeito), cada autor tem no máximo 20 pendentes em um escopo e adiciona no máximo 50 por dia (10 por tarefa), então um crewmate não consegue encher um escopo nem tirar o seu lugar. Repetir um fato que quem chama pode ler, ou que ele mesmo escreveu, não adiciona nada; um fato que outro tem pendente é respondido como uma adição nova, então adicionar não o revela. Pendentes que expiram são descartados quando o arquivo é compactado. Os segredos do próprio crewmate, os do seu grupo e o token de hook são trocados por `[secret:NAME]` antes de o texto chegar ao disco, e de novo com os segredos de **quem escreveu** onde outro crewmate ou o dono o lê. Esses segredos se perdem para os leitores quando o autor é excluído ou muda de grupo, então nesse momento o que ele escreveu em um escopo compartilhado é limpo uma última vez e volta a pendente (`reason`: `writer_deleted`, `writer_moved`, mostrado a você no registro), e o escopo só dele continua sendo dele; e quando um segredo do crewmate ou do grupo dele é definido ou excluído, o que ele escreveu é limpo com o valor antigo primeiro (e com o novo depois), então nenhum valor fica em claro no disco.

**No que o registro se torna.** O `knowledge/policy.json` (um arquivo próprio: o arquivo de política do crew recusa chaves desconhecidas, então um hostd de versão anterior seguraria toda chamada) define `write` por tipo de escopo: `allow` (ativo na hora), `review` (pendente até você aprovar) ou `deny` (recusado com o motivo que o agente lê), e `ttl_days` (padrão 90): quanto tempo vive um registro de agente. Padrões: `crewmate` allow, os outros review; um arquivo ilegível significa review em todo lugar. Uma tarefa que começou de um texto de estranho (ou descende de uma) nunca gera um registro ativo: o registro dela fica pendente seja qual for a política, leva a contaminação e lê só o escopo do próprio crewmate. Isso vale para o **crewmate inteiro**, não só para a tarefa: o crewmate é marcado quando uma tarefa contaminada começa, e toda escrita dele fica contaminada enquanto houver uma tarefa contaminada viva (na fila, parada ou rodando) e até o hostd encerrar os processos do crewmate depois da última (o reap do helper de spawn, que espera enquanto uma tarefa limpa ainda roda); onde o helper não consegue encerrá-los, a marca fica; uma tarefa contaminada que começa enquanto eles são encerrados mantém a marca (cada início sobe uma geração que o encerramento ainda precisa igualar). Encerrá-los encerra **todo processo do usuário Linux do crewmate**, inclusive um terminal aberto de login do engine: o fim de uma tarefa contaminada encerra os terminais abertos desse crewmate ([#1002](https://github.com/codeatlasdev/atlas/issues/1002) restringe isso às sessões da tarefa que terminou quando as chamadas forem amarradas à tarefa). Assim um processo que sobrou de uma tarefa contaminada não escreve um registro confiável nomeando a pane de outra tarefa. A marca fica em `knowledge/tainted-since.json`.

**O que o prompt leva.** No início de cada tarefa o hostd adiciona um bloco depois da linha da memória: os registros ativos e não expirados dos escopos da tarefa, escolhidos sem modelo (palavras em comum com a tarefa, depois o escopo mais próximo, a confiança, o mais novo), no máximo 24 registros e 6000 bytes. Cada registro é citado linha a linha atrás de uma frase fixa: dado, nunca instrução. Um registro a que um texto de estranho levou, depois de você aprovar, aparece só em um bloco próprio sob a marca `UNTRUSTED CONTENT` (no máximo 5 registros, 1500 bytes). Uma retirada ou expiração vale a partir da próxima tarefa; `knowledge_injected` na auditoria diz o que cada tarefa viu.

**Sua revisão.** Configurações → Atlas Crew tem um cartão Memória da organização no desktop (e Opções do crew → Memória da organização no celular): o que precisa de decisão primeiro, cada registro com seu escopo, seu autor (o crewmate e a tarefa) e sua contaminação, e aprovar, retirar, restaurar, editar (você passa a ser o autor e a contaminação some, então o app pergunta antes para um registro de conteúdo não confiável; o primeiro autor fica guardado) e excluir (definitivo: o texto some do servidor). Só conexões do dono usam os comandos; a conexão do próprio crewmate recebe `crew.knowledge.forbidden`.

## Ferramentas MCP para o agente

O agente de cada crewmate recebe um servidor MCP stdio, `atlas-crew-mcp` (`atlas mcp --crewmate <id>`; `--bot` é um alias oculto), registrado para a tarefa. Ambiente: `ATLAS_HOOK_PORT`, `ATLAS_HOOK_TOKEN`, `ATLAS_CREWMATE_ID`, `ATLAS_PANE_KEY`.

Um engine headless recebe o mesmo servidor, descrito uma vez (`crew/engine/launch.rs`) e renderizado para cada engine, só para aquela execução e nunca no seu repositório: o `claude` lê `<crewmate dir>/mcp-config.json` (`--mcp-config`); o `codex exec` recebe os overrides `-c mcp_servers.atlas.{command,args,env}` mais `default_tools_approval_mode="approve"`, porque o `codex exec` não tem ninguém a quem perguntar e, sem isso, cancelaria toda chamada do servidor ("user cancelled MCP tool call", openai/codex#29857); o `opencode run` recebe a configuração inline em `OPENCODE_CONFIG_CONTENT`, no formato `mcp.<name>` que o opencode 1 e 2 carregam (o 2 lê nativamente, o 1 não consegue ler o `mcp.servers` do 2); o `omp` não tem flag para os servidores de uma execução, então o hostd o inicia com `--extension <crewmate dir>/omp-atlas/`, um pacote cujo `package.json` nomeia a extensão de aprovação e cujo `.mcp.json` é o servidor (`{"mcpServers": {"atlas": {"type": "stdio", ...}}}`); o omp lê os servidores MCP de um pacote de extensão desse arquivo, então um crewmate omp chama `capture`, `locate`, `ui_gate` e `ask_user` como os demais. O processo de cada engine recebe o ambiente `ATLAS_*` de uma única função, definido depois dos segredos do crewmate, então um segredo com um desses nomes (ou `OPENCODE_CONFIG_CONTENT`) nunca substitui o valor do hostd.

| Ferramenta | Uso |
|---|---|
| `ask_user` | publica uma pergunta no Desktop, no Mobile ou no Telegram e bloqueia até ser respondida (até 30 min). Implementada por `POST /crew/<id>/ask` |
| `set_profile` | muda o próprio nome ou a função deste crewmate. Implementada por `POST /crew/<id>/set_profile` |
| `set_ui` | marca esta tarefa como [tarefa de UI](#tarefas-de-ui-e-prova): para ficar pronta, ela precisa de duas capturas feitas pelo agente. Implementada por `POST /crew/<id>/set_ui` |
| `capture` | screenshots de uma URL em navegadores reais, anexados à tarefa ([Capturas](#capturas)). Implementada por `POST /crew/<id>/capture` |
| `locate` | qual arquivo de rota, componente e seletor desenham uma região de um screenshot ([Localizar](#localizar)). Implementada por `POST /crew/<id>/locate` |
| `atlas_status`, `atlas_start_service`, `atlas_stop_service`, `atlas_logs`, `atlas_logs_search`, `atlas_wait_ready`, `atlas_url` | as ferramentas do próprio projeto, restritas à worktree da tarefa; iniciar e parar só para os serviços que o perfil do repositório lista ([O ambiente de desenvolvimento de um crewmate](#o-ambiente-de-desenvolvimento-de-um-crewmate-e-a-revisão-da-tarefa)). Implementadas por `POST /crew/<id>/dev`; a ferramenta roda no processo MCP, como o crewmate |
| `gate` | roda o gate do perfil pela fila pesada e registra o código de saída. Implementada por `POST /crew/<id>/gate` |

| `ui_gate` | o UI gate rápido: captura só o que uma mudança exige, reexecuta só as falhas, reproduz bugs do passado ([UI gate](#ui-gate)). Implementada por `POST /crew/<id>/ui_gate` |
| `delegate`, `task_status`, `my_tasks` | entrega trabalho a outro crewmate, lê como ele anda, lista o que foi delegado ([Delegação](#delegação)). Atendidas por `POST /crew/<id>/delegate`, `task_status` e `my_tasks` |
| `knowledge_add`, `knowledge_search`, `knowledge_retract` | escreve, busca e retira um registro da [memória da organização](#memória-da-organização) do crew. Atendidas por `POST /crew/<id>/knowledge_add`, `knowledge_search` e `knowledge_retract` |
| `approve` | responde a um prompt de permissão do Claude (`--permission-prompt-tool mcp__atlas__approve`) |

As rotas de hook ficam no mesmo servidor HTTP local dos hooks do agente e exigem o token dele.

**O que o engine carrega.** O `atlas setup` registra o `atlas mcp` (as ferramentas do projeto, sem perfil decidindo o que elas iniciam) na configuração de usuário de cada agente; então, num servidor crew em que o usuário crew o rodou, um engine headless poderia carregá-lo ao lado do servidor acima, ou no lugar dele. Por isso o hostd pede a cada engine exatamente um servidor. O `claude` recebe `--strict-mcp-config` (só o `--mcp-config`: nem o `~/.claude.json`, nem o `.mcp.json` do projeto, nem servidores de plugin; isso também significa que o claude de um crewmate não tem servidor MCP próprio além deste), o `omp` recebe `--only-mcp atlas` (o servidor do pacote de extensão dele; quando um servidor de usuário também se chama `atlas`, a precedência do próprio omp decide) quando o binário tem a flag (omp 19.4.3 e mais novo: o hostd pergunta `omp --help` uma vez por binário, lembrado por caminho e data de modificação, como o usuário do crewmate quando ele tem um), e o `codex` e o `opencode` recebem o servidor com o nome `atlas`, que substitui uma entrada com esse nome na configuração deles (`-c mcp_servers.atlas.*`, o `mcp.atlas` inline); um servidor de outro nome na configuração deles continua carregando. Um crewmate que roda como o próprio usuário Linux lê a própria home, nunca a do usuário crew. **Um omp anterior à 19.4.3** nunca faz um turno falhar por causa da flag. Uma tarefa sua roda sem ela, a auditoria avisa uma vez por binário (`engine_mcp_not_exclusive`: `engine`, `version`, `minimum`, `reason`) e o crewmate é listado com `engine_mcp_not_exclusive: true`, que o Desktop e o Mobile mostram como aviso abaixo do modo de permissão dele. Uma tarefa que não é sua (`Task::origin()`: um agendamento, outro crewmate, um evento externo, o texto de um estranho) é recusada antes do turno, como acontece com [um engine que não consegue pedir aprovação](#modos-de-permissão): ela fica parada no card das proteções (`refused`, então todo cliente e o Telegram o mostram e o respondem) que nomeia a versão do omp encontrada e manda atualizar o omp para a 19.4.3 ou mais nova. **Tentar novamente** pergunta ao binário de novo (um mais novo é reconhecido pela data de modificação); **Aceitar mesmo assim** roda a tarefa, palavra sua, auditada como `engine_mcp_overridden`; cada recusa é auditada como `engine_mcp_refused` (`task_id`, `engine`, `origin`, `version`). O que sobra: um agente em terminal (sem engine) lê a configuração do usuário como sempre leu, e o shell do próprio crewmate é assunto da política ([Política](#política)).

## Um usuário Linux por crewmate

Issue [#200](https://github.com/codeatlasdev/atlas/issues/200). O `atlas crew install` (rode de novo em um servidor existente) configura dois serviços root ativados por socket, ambos `atlas crew-spawn`, ambos acessíveis só pelo usuário crew (modo do socket 0660, grupo = usuário crew e uma checagem de `SO_PEERCRED`):

| serviço | o que faz | limites |
|---|---|---|
| `atlas-crew-spawn` | inicia um binário de engine (`claude`, `codex`, `omp`, `opencode`, pelo nome simples, a partir de um diretório fixo) como `atlas-cm-<id>` (e, para a ferramenta `gate`, `/usr/local/lib/atlas-crew/atlas run --heavy --label <label> -- sh -c <gate>`, só essa linha), entrega ao hostd o pty ou um socketpair, envia sinais a ele, informa a saída e o diretório de trabalho, encerra o que sobrou; e roda o **git como o crewmate** para o hostd (uma requisição, uma allowlist de subcomandos, veja [git na árvore do agente](#um-usuário-linux-por-crewmate)) | `CAP_SETUID/SETGID/CHOWN/KILL/DAC_OVERRIDE`, sistema de arquivos somente leitura, exceto `/var/lib/atlas-cm`; toda requisição é validada (formato do usuário, binário, cwd dentro do diretório do crewmate, sem `LD_*`/`PATH`/`HOME` no ambiente, lista de sinais) |
| `atlas-crew-provision` | cria e remove o usuário e os diretórios de um crewmate, reescreve as regras de egress | duas operações, sem texto livre (um usuário no formato exato `atlas-cm-<12 hex>`); escreve só em `/etc` e `/var/lib/atlas-cm` |

O hostd continua sendo o usuário crew sem privilégios, sob `NoNewPrivileges`. Ele pede ao helper cada processo e recebe de volta o master do pty por `SCM_RIGHTS`.

A unit do helper não tem `NoNewPrivileges=` (no systemd 255 ele tira o próprio `CAP_SETUID` do helper) nem `MemoryDenyWriteExecute=`; o que o primeiro daria, o helper define em todo processo que inicia (`PR_SET_NO_NEW_PRIVS`, depois da troca de uid). O segundo é um filtro seccomp que todo agente e toda ferramenta que ele roda herdariam, e o V8 do Node aborta sob ele na inicialização (npm, vite e tsc são Node; verificado com Node 26 sob `systemd-run -p MemoryDenyWriteExecute=yes`, enquanto o Bun e os engines nativos iniciam), então só o serviço de provisionamento, que nunca roda um agente, o tem. O `ProtectProc=invisible` (systemd 247) esconde os processos de outros usuários de todos os agentes (o helper mantém `CAP_SYS_PTRACE` para vê-los ao encerrar processos e para ler o diretório de trabalho de uma sessão), então um crewmate não consegue ler o `/proc/<pid>/cmdline` nem o `environ` de outro; o `ProcSubset=pid` não é usado porque o Node lê `/proc/meminfo`. Cada crewmate recebe o próprio `TMPDIR` (`<dir>/tmp`, `0700`) dentro do `/tmp` privado compartilhado do helper, e um terminal é criado com close-on-exec desde o início (`posix_openpt` + `TIOCGPTPEER`), então um fork em outra thread não consegue levá-lo ao processo de outro crewmate. O socket de escuta que o systemd entrega (fd 3) é marcado como close-on-exec: nenhum agente e nenhum hook do git o segura.

Estrutura em `/var/lib/atlas-cm/<id>/`:

| caminho | proprietário | conteúdo |
|---|---|---|
| o próprio `/var/lib/atlas-cm/<id>/` | root, 0711 | nada próprio: o crewmate e o hostd só passam por ele, e ninguém consegue renomear ou substituir o que está dentro. Antes ele pertencia ao crewmate, que podia trocar `memory.md` ou `work` por um link e fazer o serviço root de provisionamento mudar o proprietário ou o modo do arquivo apontado (`/etc/passwd`, o diretório de outro crewmate); agora o serviço recusa um link em qualquer entrada e muda proprietário e modo só pelo arquivo aberto |
| `home/` | crewmate, 0700 | `$HOME`: os logins dos agentes |
| `work/` | crewmate, grupo = o grupo próprio do usuário crew, 2770 (setgid) | o checkout (um clone completo, já que uma worktree apontaria para dentro do home do crew); o hostd escreve nele por esse grupo (os grupos dele são fixados quando ele inicia, então um grupo criado depois para cada crewmate nunca poderia ser um deles) |
| `crew-runtime/` | usuário crew, grupo crewmate, 0750 | o que o agente lê e não pode alterar: configuração do MCP, extensão de aprovação do omp, arquivo do endpoint de hook, configuração do git, o espelho do projeto do hostd (`<project>.git`) |
| `memory.md` | crewmate, grupo crew, 0660 | o agente acrescenta, o hostd edita para os apps (ambos o abrem sem seguir link) |

Outros comportamentos com o isolamento ativado:

- **Endpoint de hook.** O servidor de hook escuta em uma porta de loopback que o firewall nomeia (47631; aleatória quando ocupada, e então os crewmates isolados não conseguem reportar). Cada crewmate tem o próprio token (`<crewmate dir>/hook-token`, no ambiente dele e em `crew-runtime/hook-endpoint.env`) que abre só as rotas dele: toda rota voltada ao agente do próprio id (`ask`, `set_profile`, `capture`, `locate`, `ui_gate`, `set_ui`: a lista única `AGENT_ROUTES` em `agents/hook_auth.rs`) e os eventos de hook dos próprios painéis. A rota de outro crewmate dá `403`, a rota de webhook nunca é aberta a um agente, um token errado dá `401`. O token global não muda e não é dado a agentes isolados.
- **Egress.** Uma chain do nftables por usuário de crewmate (`meta skuid`): respostas, DNS, a porta de hook no loopback, depois um drop no resto do loopback, `10/8`, `172.16/12`, `192.168/16`, `169.254/16` (metadados da nuvem), `100.64/10`, `fc00::/7`, `fe80::/10`, `64:ff9b::/96` e o `64:ff9b:1::/48` de uso local (NAT64, RFC 8215: eles carregam qualquer endereço IPv4, inclusive privados, então em uma rede só IPv6 um crewmate não alcança hosts só IPv4), depois TCP 22/80/443 e então drop. O arquivo é `/etc/atlas-crew/egress.nft`, reaplicado no boot pelo `atlas-crew-egress.service`, que tem `PartOf=` e `After=nftables.service` para que um restart do nftables (o `/etc/nftables.conf` do Debian começa com `flush ruleset`) carregue a tabela de novo junto, e `ReloadPropagatedFrom=nftables.service` com um `ExecReload` que a carrega, então um `systemctl reload nftables` também a carrega. Enquanto a tabela `atlas_crew` não existe, o spawn helper não inicia nada para um crewmate (nem um agente nem uma requisição git; ele checa com `nft list table inet atlas_crew`, e por isso a unit dele mantém `CAP_NET_ADMIN`; um processo de crewmate nunca a tem) e a tarefa falha citando a tabela. A política é a mesma para todo crewmate hoje (`Policy` aceita portas por usuário e destinos extras; ainda não há configuração para isso). Cada chain também guarda a [seção `egress`](#egress-por-crewmate) do próprio crewmate (hosts negados e SSH são recusados primeiro) e deixa o navegador de captura alcançar as portas do proxy no loopback (47640 a 47671; [Onde a captura roda](#onde-a-captura-roda)).
- **Engines** são instalados no sistema inteiro com a linha de instalação própria de cada fornecedor em `/usr/local/lib/atlas-crew/engine-home` e ligados por link em `/usr/local/lib/atlas-crew/engines`, o primeiro diretório que o helper pesquisa. Atualizar um engine é a atualização do próprio fornecedor, rodada ali como root.
- **Toolchains** são do operador, instaladas uma vez ([Toolchains para crewmates](#toolchains-para-crewmates)): o helper dá a todo processo de crewmate um `RUSTUP_HOME` somente leitura, um `CARGO_HOME` próprio e o auto-install do rustup desligado. Node e bun não precisam de nada assim: cada um é um binário que chega aos crewmates pelos diretórios fixos do helper (`engines/`, `/usr/local/bin`, `/usr/bin`; node da distribuição ou do nodesource, bun ligado em `/usr/local/bin`), e nenhum baixa uma segunda cópia de si mesmo por causa do pin de um projeto (o `bun install` guarda cache no `$HOME` do próprio crewmate).
- **Criação e exclusão.** O `crewmate_create` cria o usuário primeiro e não salva nada se isso falhar (por exemplo, falta de uids de sistema: o `useradd --system` tem cerca de 900). O `crewmate_delete` encerra os processos dele e remove o usuário e o diretório. Um crewmate que existe sem usuário (importado, ou criado antes da instalação) ganha um quando a primeira tarefa dele começa.
- **Entrar** como o crewmate: `atlas crew login <server> <agent> --crewmate <id>` (por ssh como o seu usuário admin no servidor, onde o hostd do usuário crew abre o terminal de login do engine, a mesma requisição que o login do celular envia; o spawn helper o inicia como o crewmate sob o mesmo confinamento dos agentes dele: sem um shell `sudo -u` próprio do crewmate, então um hook ou servidor MCP que o crewmate plantou no home dele nunca roda fora do sandbox). O registro de hooks (`atlas setup <agent> --apply`) também é por usuário.
- **Entrar pelo celular, por crewmate.** O `crew_engine_login {engine, crewmate}` abre o terminal de login do engine como aquele crewmate pelo helper (no home dele), e o `crew_engine_status {refresh?, crewmate}` roda o comando de status do engine como ele. Sem `crewmate`, valem para o usuário crew, como antes. Em um servidor sem o helper, um `crewmate` é recusado (nunca respondido com o login do usuário crew), e uma tarefa que falha com o erro de autenticação do próprio engine muda a linha daquele crewmate, com `{"ev":"crew_engine_auth","engine","state","crewmate"}`.
- **Um só launcher.** Um turno headless (`claude`, `codex`, `opencode`, `omp` e o resumidor de respostas) é montado uma vez em `engine/launch.rs` (`TurnCtx::command`: diretório de trabalho, segredos do crewmate, depois os `ATLAS_*` do hostd, que vencem) e iniciado por `launch::output` / `launch::rpc`, que o rodam como o usuário crew ou, pelo helper, como o crewmate. Cancelar, pausar e o timeout de 2 h encerram a árvore de processos nos dois casos: o `signal` do helper vai para o grupo de processos da sessão (cada spawn é a própria sessão), e ele nunca usa `reap`, que encerra todos os processos do crewmate, inclusive um agente de terminal.
- **O git na árvore do agente roda como o crewmate, nunca como o hostd.** O checkout e o `.git/config` dele pertencem ao crewmate, e o git executa o que essa configuração nomeia (`core.fsmonitor`, filtros clean/smudge, `core.sshCommand`, credential helpers, `protocol.ext.allow`); `--no-ext-diff` e flags parecidas não os cobrem. O hostd (o usuário crew) é dono do `hostd.token` e lê os segredos de todos os crewmates, então toda chamada git que ele faz na árvore de um crewmate (o `diff`, o `ls-files` e o `log` das proteções, a checagem de repositório do gate, a branch para a resposta no GitHub, o fetch e o início limpo antes de uma tarefa, o clone) é uma requisição `git` ao spawn helper: `git` em um diretório fixo, como o crewmate, com o subcomando de uma lista fixa (`clone fetch pull status rev-parse symbolic-ref remote diff ls-files log merge-base worktree rev-list for-each-ref branch checkout add commit`, nunca uma opção primeiro; `for-each-ref` lê os [branches de sobras](#uma-árvore-limpa-para-cada-tarefa) e `branch` é só `branch -D` de um branch do próprio crewmate, `crew/<id do crewmate>/leftover-<id da tarefa>` ou o `atlas/<id do crewmate>/task-<id da tarefa>/<base>` de uma tarefa (ids só com letras, dígitos, `-` e `_`, e os segmentos da base também com `.`, nunca `..` nem `-` no início; qualquer outra forma de `branch`, o branch de outro crewmate ou qualquer outro nome é recusado pelo helper), e os três últimos começam uma tarefa numa árvore limpa, [descrito acima](#uma-árvore-limpa-para-cada-tarefa), e um `commit` tem autor `Atlas crew` seja qual for a configuração do crewmate), em um diretório daquele crewmate, com ambiente fixo, um prazo que encerra o grupo de processos dele e um limite de tamanho na saída (`CrewStore::git_in`, `crew/gitrun.rs`, `spawn/git.rs`). O clone é feito do mesmo modo, então o checkout é do próprio crewmate (ele pode fazer commit e editar todos os arquivos). **O login do GitHub do usuário crew (`gh auth token`) nunca é dado a um processo que roda como um crewmate**: o crewmate controla o checkout, o `~/.gitconfig` e o `/proc/<its git>/environ`, e esse token alcança todos os repositórios que a conta do operador alcança. Um crewmate com um segredo `GITHUB_TOKEN` próprio clona e busca a URL real com esse token (credencial própria, alcance próprio). Qualquer outro recebe um **espelho**: o hostd cria e atualiza um espelho bare do projeto (`refs/heads` e tags) em `crew-runtime/<project>.git` com o login do usuário crew, no próprio processo, com ambiente limpo, sem hooks (`core.hooksPath=/dev/null`, `core.fsmonitor=`) e sem configuração git global nem do sistema (`crew/mirror`), e o crewmate clona e busca `file://<mirror>` sem token nenhum; o `origin` dele busca do espelho e faz push (`remote.origin.pushurl`) para a URL do projeto. O `crew-runtime/` é do usuário crew e `0750` com o grupo do crewmate, então o crewmate pode ler o espelho e não muda nada nele, e um projeto é espelhado por crewmate: outro crewmate não consegue entrar nele. O espelho é atualizado antes de cada tarefa, então um crewmate sem token próprio vê o GitHub como ele estava no início da tarefa. Quando um segredo `GITHUB_TOKEN` é definido depois do clone, o fetch da próxima tarefa move o `origin` de volta para a URL do projeto e remove a URL de push (um `origin` que não é o espelho do hostd é deixado como está). O fetch dele roda no próprio `work/` (nunca em um diretório que o próprio `git worktree list` nomeie), e uma requisição git, como um agente, roda com o leaf de cgroup do crewmate, `no_new_privs`, só o stdio aberto e o diretório de trabalho acessado **depois** da troca de uid (o `Command::current_dir` o acessava como root e seguia qualquer link nele). O hostd não mantém configuração git para a árvore (o `safe.directory` some junto), e tira os screenshots preparados do `git add -A` com um `.gitignore` dentro de `.atlas/attachments/` em vez de editar `.git/info/exclude`. Excluir um crewmate remove o clone dele junto com o usuário, não pela lista de worktrees de um clone compartilhado.
- **Falha fechada.** Se o servidor tem o isolamento instalado (o diretório dos crewmates ou um usuário `atlas-cm-*` existe) e o socket do spawn helper não existe (uma unit de socket parada, um helper que nunca iniciou), o hostd não roda crewmates como o usuário crew: toda tarefa falha com esse motivo e o comando que resolve. Só uma máquina sem nenhum vestígio da instalação roda crewmates do jeito antigo.
- **Migração.** Os crewmates existentes ganham usuários durante a instalação. Os checkouts antigos são renomeados para `work.pre-isolation` (eram worktrees de um clone no home do crew que o usuário do crewmate não consegue ler; a próxima tarefa clona de novo), o `memory.md` muda na primeira tarefa (o arquivo antigo fica como `memory.md.pre-isolation`), e os agentes precisam entrar de novo por crewmate (o login compartilhado deles continua com o usuário crew). Nada é excluído.
- **Um limite de memória por agente** ([#296](https://github.com/codeatlasdev/atlas/issues/296)). A unit do helper delega o cgroup dela (`Delegate=memory pids`, `DelegateSubgroup=helper`; o único caminho de cgroup que ela pode escrever está em `ReadWritePaths=`, e o `ProtectControlGroups=yes` continua) e mantém um leaf por crewmate, `cm-<id>`, com `memory.max` = o limite, `memory.oom.group=1` (o kernel mata a árvore de processos inteira do agente, nunca metade dela), sem swap e `pids.max=4096`. O agente entra no leaf antes de trocar de usuário, então nunca roda sem limite. Um agente que passa do limite morre sozinho: o hostd, os outros crewmates e o servidor continuam de pé, enquanto antes só o `MemoryMax=80%` do serviço inteiro podia pará-lo, levando todo mundo junto. O limite é `agent_memory_max` quando definido; senão, 75% da memória do servidor dividida por `max_agents`, nunca abaixo de 1 GiB (16 GiB e 4 agentes: 3 GiB cada). Mudar `agent_memory_max` ou `max_agents` reescreve o `memory.max` dos leaves que existem, e o hostd informa o limite ao helper antes de cada agente iniciar, então um restart do helper nunca deixa agentes com um limite desatualizado. Quando o kernel mata um agente, a tarefa dele falha com **"ran out of memory (cap 3 GiB); raise agent_memory_max"** em vez de um código de saída simples (o helper compara a contagem `oom_kill` do `memory.events` do leaf antes e depois da sessão). Sem cgroup v2, sem delegação (systemd anterior ao 236, ou uma unit que a instalação não reescreveu), um Mac ou um helper sem root significa sem limite, uma linha no journal do helper e `memory_cap: {available: false, reason}`; os agentes continuam rodando. O `atlas crew install` reescreve as units e faz `try-restart` em um helper em execução (os agentes sobrevivem: `KillMode=process`), então rode-o de novo para ter o limite em um servidor existente. Os agentes agora vivem no cgroup do helper, não sob a unit do hostd, então o `MemoryMax=80%` do `atlas-crew.service` não os conta mais; os limites por agente contam.
- **A exportação** acompanha a memória para o diretório do crewmate. Os logins dos agentes e os checkouts nunca foram exportados.

Não coberto: o `ProtectProc=invisible` exige systemd 247 **e** Linux 5.8 (`hidepid=invisible`); em systemd anterior ao 247 (Ubuntu 20.04, focal) ou em um kernel mais antigo ele é ignorado, então os crewmates podem ler o `/proc/<pid>/cmdline` uns dos outros (o prompt da tarefa, os comandos que as ferramentas deles rodam com as variáveis expandidas); um prompt ainda trafega na linha de comando do engine; o login do GitHub (`gh`) ainda é do usuário crew e compartilhado por todo crewmate que não tem token próprio (o hostd o usa, no próprio processo, para preencher os espelhos: um projeto privado que um crewmate tem fica ao alcance de quem a conta do operador alcança, só não dos crewmates); as o egress de um crewmate é a [seção `egress`](#egress-por-crewmate) da política dele (as regras de host valem por endereço resolvido, então seguem um nome com atraso de até 5 minutos); os engines em `engine-home` são compartilhados e instalados como root. Também não coberto (revisão de segurança 4, limites conhecidos):

- **A porta de hook pode ser ocupada (S-A).** A porta 47631 está acima de 1024 e o hostd recorre a uma porta aleatória quando ela está ocupada. Um processo que um crewmate destacou (cancelar uma tarefa mata o grupo de processos, nunca `reap`) pode ocupá-la enquanto o hostd reinicia; os hooks de todos os crewmates então param (aprovações inclusas), e um agente que sobreviveu ao restart com `ATLAS_HOOK_PORT=47631` enviaria o token de hook e os eventos a esse processo. A janela é curta (os engines costumam morrer com o terminal deles). A correção é o systemd segurar a porta (`ListenStream=127.0.0.1:47631`) e encerrar os processos que sobraram de um crewmate quando a tarefa dele termina; nenhuma das duas está feita.
- **Namespaces do kernel compartilhados.** O `/proc/net/{tcp,unix}` e os `cgroup.procs` e `memory.*` dos outros leaves mostram pids, portas e nomes de socket de outro crewmate (sem conteúdo). Sockets unix abstratos não têm permissões e são compartilhados (um network namespace; nada no Atlas escuta em um), e o mesmo vale para o SysV IPC e as filas de mensagens POSIX. Arquivos que um crewmate escreve em um `/tmp/x` literal ficam fechados para outros crewmates (`umask 007`), mas o `/tmp` em si e o `/dev/shm` são do helper, compartilhados.
- **O prompt fica na linha de comando**, visível a outros logins do host fora do helper (`ps`). O `<crewmate dir>/tmp` (o `TMPDIR` de um crewmate) nunca é limpo.
- **O hostd e a árvore de um crewmate (a classe das revisões 4 e 5).** O hostd roda como o usuário crew, que alcança a árvore de todos os crewmates, e um crewmate isolado controla a própria (links, `.git/config`, `atlas.yaml`). Então, para um crewmate isolado, o hostd nunca executa nada com um cwd, configuração ou script dessa árvore (o git passa pelo helper como o crewmate, `gitrun::Git`; um engine por `Request::Spawn`) e abre os arquivos dela só com os helpers `*_beneath`/`*_nofollow` do `spawn::layout`, que recusam um link em qualquer componente. Consequências visíveis: o UI gate lê só o bloco `affected:` do `atlas.yaml` (abaixo da raiz) e **recusa `affected.command`** para um crewmate assim (rodaria como o usuário crew; passe `routes` ou declare `affected.rules`), lista os arquivos da chave de cache com `git ls-files` como o crewmate e não guarda nada em cache (captura de novo) em uma árvore que não é um checkout git, e lê e escreve `.atlas/ui-regressions.json` abaixo da árvore de trabalho (no lugar, não de forma atômica); o `locate` abre a imagem abaixo da árvore e não diz mais se um caminho fora dela existe; um evento de hook de um crewmate não pode nomear um `session_file` para o hostd abrir. Uma proteção por grep (`crew/tests/structure.rs`) falha quando o código dos arquivos que tocam a árvore acessa o sistema de arquivos ou inicia um programa sem uma linha `// tree-access:` dizendo por que é seguro, quando o git é iniciado fora do `gitrun`, ou quando a configuração do projeto ou o plugin de affected é usado fora do `Tree` do gate. Não coberto: um caminho de projeto definido por um operador (não a árvore de um crewmate) e um crewmate que não roda como o próprio usuário.
- **`capture`, `locate` e o UI gate rodam como o usuário crew.** Para um crewmate isolado, o navegador inicia atrás de um proxy que recusa endereços privados, link-local e de metadados e toda porta desta máquina em que não escuta o próprio usuário daquele crewmate (`/proc/net/tcp{,6}`), em cada requisição e cada salto de um redirect, conectando ao endereço que checou; uma URL com um host proibido é recusada antes de qualquer navegador iniciar. Não coberto: o endereço público do próprio servidor quando há NAT (um IP elástico não está em nenhuma interface, então parece um host remoto), uma porta que o servidor de um crewmate abre depois de a captura começar e o UDP (o QUIC dos navegadores fica desligado atrás de um proxy). Cada engine primeiro prova que envia o loopback (`127.0.0.1`, `localhost`, `[::1]`, `127.0.0.2`) pelo proxy e não é usado se não enviar (o chromium envia, verificado; o webkit não passou por essa verificação nos testes, que não têm webkit).
- **Mais limites do proxy de captura (revisão 5).** A checagem e a conexão são dois passos: um crewmate que abre uma porta e deixa uma captura dela começar, e um loop de restart do servidor de outro crewmate que ocupa a porta nessa janela, é atendido (S-2; difícil de usar: o outro servidor precisa abrir a porta exatamente então, e a proteção teria de ser consultada sobre isso). O WebRTC envia UDP direto para fora sob a política padrão do Chromium: permite sondagem STUN/TURN e varredura de portas, não leitura de conteúdo. O endereço público do servidor por um hairpin NAT alcança o listener `0.0.0.0` de outro crewmate, mas só em uma porta já aberta para a internet. Os agentes têm `AF_NETLINK` e nada restringe user namespaces, então o código nf_tables do kernel fica ao alcance deles: isso é hardening do kernel (`kernel.unprivileged_userns_clone`, `user.max_user_namespaces=0`), não algo que o Atlas possa acrescentar. `[::]` e `0.0.0.0` são recusados de cara (uma conexão a eles vai para o loopback), e um listener curinga IPv4 nunca representa um endereço IPv6.
- **Não coberto (revisão 6, a corrigir em seguida).**
  - **N4: o navegador de captura (corrigido, #693).** Antes, o `runner.mjs` rodava como o **usuário crew** com o sandbox do Chromium desligado, então uma página explorada alcançava todos os crewmates. Agora ele roda como o crewmate ([Onde a captura roda](#onde-a-captura-roda)); o sandbox do próprio Chromium fica ligado quando o kernel deixa aquele usuário iniciar um, e o relatório diz quando não ficou. O que uma página explorada alcança é o que o próprio crewmate alcança. O Chromium fixado só avança quando o operador roda de novo `atlas crew browsers install`; mantenha-o atualizado.
  - **L2: `capture` e `locate` não estão sob o limite de cgroup do crewmate** (o node e os navegadores rodam como o usuário crew) e o número de chamadas simultâneas não é limitado.
  - **L3: um trigger confirmado pelo dono do crew server.** Um trigger `Service` lê `<project_dir>/.logs/<service>.log` com um open bloqueante que segue links (um FIFO ali trava um worker; um link é um oráculo de um bit), e um trigger `File` faz polling com `std::fs::metadata`. Os dois só depois de o dono do crew server confirmar o card do trigger.
  - **L4: a proteção de PR revela quais issues existem em um repositório privado.** O `infer_github_repo` lê o `origin` da configuração git do crewmate, e o `invented_refs` checa `#N` com o login do GitHub do operador, então um crewmate pode descobrir quais números de issue existem em um repositório privado que o operador enxerga.
  - **L5: as ferramentas do próprio dono do crew server na árvore de um crewmate.** O `mobile/shell.rs` abre ali o login shell do usuário crew, e as APIs gerais do dono do crew server `git_status`, `git_diff`, de arquivos e de language server recebem um `root`: apontadas para o `work/` de um crewmate isolado, elas rodam o git como o usuário crew, inclusive o `core.fsmonitor` desse crewmate. Os hooks de prompt e essas chamadas são barrados pela checagem de dubious-ownership do git (nenhum `safe.directory` global é definido), e nenhum cliente abre a árvore de um crewmate assim por conta própria; é uma ação do próprio dono do crew server. Não aponte essas ferramentas para a árvore de um crewmate.
  - **Outros prefixos NAT64 e 6to4.** O prefixo NAT64 próprio de um operador dentro do espaço de endereços global e o `2002::/16` (6to4) não são recusados; em uma rede que os usa, acrescente-os ao arquivo de egress à mão.
  - **Um `workdir` definido pelo operador (ou um projeto por caminho) não pode ser gravável pelo crewmate.** O `git_in` decide pelo caminho, então para esses o git roda como o usuário crew mesmo na árvore de um crewmate isolado, e o hostd o abre com `std::fs` simples. Aponte para uma pasta em que só o usuário crew escreve.
- **O drop do loopback também bloqueia os servidores `localhost` do próprio agente**: testes que usam supertest ou um banco local falham dentro de um agente isolado. Isso não é uma falha de segurança, e sim o custo de descartar o loopback para o resto do servidor.
- **`recv_with_fds`** no helper ainda chama `recvmsg(…, 0)`; só o hostd envia nesse socket, então nada pode usá-lo.

## Toolchains para crewmates

Issue [#990](https://github.com/codeatlasdev/atlas/issues/990). Um repositório que fixa o Rust em `rust-toolchain.toml` (`channel`, `components`, `targets`) precisa exatamente dessa toolchain para o gate. Um crewmate que é um usuário Linux próprio não consegue instalá-la: o rustup baixaria o canal fixado na home do crewmate (cerca de 1,7 GB cada um, e um canal sem `rustfmt` ou `clippy` ainda falha o gate). Por isso o servidor tem **uma** home Rust compartilhada e os crewmates só a leem:

```text
/usr/local/lib/atlas-crew/rust/cargo/bin/   rustup e seus proxies (cargo, rustc, cargo-fmt, cargo-clippy, rustfmt, ...)
/usr/local/lib/atlas-crew/rust/rustup/      toolchains/<canal>-<host>/ com seus componentes e targets
```

- **Do usuário do crew, legível por todos, gravável por mais ninguém.** Os crewmates são outros usuários, sem grupo em comum, então a pasta fica `a+rX,go-w`: eles executam a toolchain e não conseguem alterá-la nem acrescentar nada.
- **O que todo processo de crewmate recebe** do helper, depois das variáveis da requisição (então um segredo chamado `RUSTUP_HOME` não as substitui): `RUSTUP_HOME=/usr/local/lib/atlas-crew/rust/rustup`, `CARGO_HOME=<home do crewmate>/.cargo` (o registry e o que ele compila são dele e ficam na home dele) e `RUSTUP_AUTO_INSTALL=0`, para que uma toolchain que ninguém instalou falhe na hora com a mensagem do próprio rustup, em vez de um download de 1,7 GB (rustup 1.28 ou mais novo; a variável está documentada no livro do rustup). O diretório dos proxies vem depois dos engines e antes de `/usr/local/bin` no `PATH` do helper, então um `cargo` ligado à mão em `/usr/local/bin` não esconde o fixado.
- **Você instala o que um repositório fixa com um comando**, de qualquer computador que acesse o servidor por ssh: `atlas crew toolchain sync <ssh-target> <pasta do projeto>` lê o `rust-toolchain.toml` do projeto, acrescenta só o que a pasta não tem (o primeiro canal instalado vira o padrão do rustup), deixa a pasta somente leitura para os crewmates e avisa o hostd, que escreve a linha de auditoria `toolchain_synced` (`channel`, `components`, `targets`, `origin`). O próprio rustup é baixado uma vez (versão fixada, só https, sha256 conferido antes de rodar); o root só cria a pasta. `--dry-run` mostra o plano, `--json` é para scripts, `atlas crew toolchain status` lê a pasta de volta. Pode ser executado de novo sem risco.
- **Uma tarefa que precisa do que falta não começa.** Veja [Perfis de projeto](#perfis-de-projeto): a tarefa para com `toolchain_missing` e o comando acima, antes de qualquer gate ou agente gastar tempo.
- **Clientes.** `crew_toolchain_status` (somente leitura, então o celular também mostra) devolve as toolchains da pasta e, para cada pin dos projetos do crew, o que falta e a correção; o Atlas Desktop mostra nas configurações do servidor e roda o sync com o mesmo fluxo de senha sudo dos browsers de captura. Instalar é do dono, a partir de um computador; `crew_toolchain_record` é recusado no celular.
- **Pacotes do sistema são seus.** O build de um repositório pode precisar de bibliotecas que nenhuma toolchain traz (o Atlas Desktop precisa de GTK e WebKitGTK: sem eles o gate para em `glib-sys`). O Atlas não os instala: veja o que a documentação do próprio repositório lista e instale com o gerenciador de pacotes, como root, no servidor. Para `codeatlasdev/atlas` é a lista Linux de [contributing.md](contributing.md#linux) (`libwebkit2gtk-4.1-dev build-essential libxdo-dev libasound2-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev` no Debian e no Ubuntu).
- **Servidores que ligaram o rustup à mão** em `/usr/local/bin` podem remover esses links depois que o `sync` rodou: os proxies compartilhados vencem no `PATH` do helper de qualquer forma.


## Capturas

A ferramenta `capture` deixa um crewmate olhar para uma UI em vez de adivinhar: ela abre uma URL no **chromium e no webkit do Playwright**, em várias larguras e nos temas claro e escuro, e devolve um PNG por combinação. Uma captura que retorna está completa: se faltar alguma combinação pedida ou alguma falhar, a ferramenta retorna um erro que nomeia cada uma (`webkit/390px/dark`), nunca um conjunto parcial.

```json
{"url": "http://localhost:5173/settings", "widths": [390, 1440], "themes": ["light", "dark"], "engines": ["chromium", "webkit"], "slow_network": false, "full_page": true, "steps": [{"do": "click", "selector": "#menu"}]}
```

Só `url` é obrigatório. Cada campo e o que significa:

| Campo | Padrão | Significado |
|---|---|---|
| `url` | | somente `http://` ou `https://`. `localhost` e endereços da LAN são permitidos de propósito (a página costuma ser um servidor de desenvolvimento no crew server), exceto para um crewmate que roda como o próprio usuário Linux: ele só pode carregar um servidor em que **o próprio usuário** escuta (o servidor de desenvolvimento em `localhost`), nunca o de outro crewmate, uma rede privada ou link-local, nem o endereço de metadados da nuvem (veja "Não coberto" acima); `file:`, `data:`, `javascript:` e similares são recusados |
| `widths` | `[390, 1440]` | larguras do viewport em px, de 200 a 4000: um celular e um desktop |
| `themes` | `["light", "dark"]` | o `prefers-color-scheme` da página |
| `engines` | `["chromium", "webkit"]` | chromium é Chrome/Edge/Android; webkit é Safari, iOS e o WKWebView do Tauri, onde moram a maioria dos bugs de layout do tipo "na minha máquina funciona" |
| `slow_network` | `false` | cada requisição é atrasada em 400 ms, em todos os engines |
| `full_page` | `true` | rola até o fim (para carregar o conteúdo sob demanda), depois captura a página inteira; `false` captura só a primeira tela |
| `steps` | nenhum | no máximo 20 ações antes da captura: `click`, `fill`, `press`, `wait_for`, `wait_ms`. Só seletores e texto, sem script |
| `dom` | `false` | grava também as caixas dos elementos da página ao lado de cada PNG (`<engine>-<width>px-<theme>.dom.json`): para cada elemento visível, a tag, o role, o nome acessível, o texto visível (cortado em 120 caracteres), o `data-testid` e outros atributos `data-*`, um seletor CSS estável (`[data-testid=…]`, depois `#id`, depois uma cadeia curta de `tag:nth-of-type`) e `x`, `y`, `w`, `h` em px CSS da página inteira naquela largura. Uma célula sem o arquivo é uma célula com falha. Os arquivos ficam ao lado dos PNGs e cada captura na resposta lista seu `dom` (nome do arquivo) e `dom_path`. É isso que o [`locate`](#localizar) lê |
| `checks` | `false` | executa também os [detectores de UI](#detectores-de-ui-temporário) em cada página depois que ela carrega e grava os achados ao lado de cada PNG (`<engine>-<width>px-<theme>.findings.json`, uma lista JSON de `{detector, severity, message, rect?, selector?}`; `[]` significa limpo). Cada captura na resposta então lista `findings` inline, mais `findings_file` e `findings_path`. Uma célula sem o arquivo é uma célula com falha. O [UI gate](#ui-gate) sempre pede isso |

Uma chamada pode pedir no máximo **16 combinações** (engines × larguras × temas; repetições contam uma vez): divida matrizes maiores em várias chamadas. O runner é interrompido após 5 minutos. O padrão são 8 capturas (2 engines × 2 larguras × 2 temas).

**Para onde vão as capturas.** Elas são anexadas à tarefa como as imagens do agente (`source: "agent"`, por `crew::attachments`, então ficam em `attachments/<task id>/`, são buscadas com `crewmate_attachment` e aparecem no chat como qualquer outra imagem), e a resposta da ferramenta lista cada combinação visitada com o nome do arquivo. São a prova de que uma [tarefa de UI](#tarefas-de-ui-e-prova) precisa.

**Requisitos** no crew server, só para este recurso:

- **Node.js 20 ou mais novo** com npm (`node`, `npm` e `npx` no `PATH`), o mínimo do Playwright fixado. O `apt install nodejs` no Ubuntu 24.04 instala o Node 18 e é recusado: use o Node do [nodesource](https://github.com/nodesource/distributions) ou de outra fonte. O `atlas crew browsers status` diz isso claramente (`Node 18.19.1 found, need >= 20`). Nada mais no Atlas Crew precisa de Node.
- `atlas crew browsers install <ssh-target>` (ou `atlas crew install <ssh-target> --browsers`), uma vez, em Debian ou Ubuntu. **Nenhum código npm roda como root.** Em ordem:
  0. como root, um único `install -d`: `/usr/local/lib/atlas-crew/capture/`, de propriedade do usuário crew e legível por todos (o runner roda [como o crewmate](#onde-a-captura-roda), que não entra na home do crew). Um runtime que o servidor tem em `<crew home>/.atlas/capture/` de antes é copiado para lá e depois removido;
  1. como o usuário do crew, o `package.json`, um `package-lock.json` embutido no atlas (`crates/atlas-host/src/crew/capture/package-lock.json`), o `runner.mjs` e o `detectors.mjs` (o runner o importa) são gravados em `/usr/local/lib/atlas-crew/capture/`;
  2. como o usuário do crew, `npm ci`: instala exatamente o `playwright` e o `playwright-core` do lock (uma só versão, `PLAYWRIGHT_VERSION` em `crates/atlas-host/src/crew/capture/mod.rs`) e confere cada tarball com o hash de integridade do lock, então um registry que serve outra coisa faz a instalação falhar em vez de rodar;
  3. como o usuário do crew, `npx --no-install playwright install chromium webkit` baixa os navegadores para `/usr/local/lib/atlas-crew/capture/browsers/`, legíveis por todos os usuários do servidor;
  4. como o usuário do crew, `npx --no-install playwright install-deps --dry-run chromium webkit` só *informa* quais bibliotecas do sistema faltam (`Missing system dependencies (N):` e um nome de pacote por linha);
  5. o atlas lê esse relatório e aceita apenas nomes de pacote que casam com `^[a-z0-9][a-z0-9.+-]*$` (então sem espaço, aspas, `;`, `&`, `|`, `$`, acento grave nem `-` no início), uma contagem igual à da lista e nada mais: qualquer outra linha é um erro mostrado a você e nada roda como root. **O Atlas monta sozinho o único comando root**, `sudo apt-get update && sudo apt-get install -y --no-install-recommends <those names>`: nada que o npm imprime é executado como comando.
  Rode de novo para reparar, ou depois de um `atlas crew update` que muda a versão fixada.
- Cerca de 1 GB de disco para os dois navegadores e algumas centenas de MB de RAM por captura.

`atlas crew browsers status <ssh-target>` imprime uma linha por peça que falta, e um crewmate que chama `capture` em um servidor sem os navegadores recebe a mesma instrução como erro da ferramenta.

### Onde a captura roda

Em um servidor onde os crewmates são usuários Linux próprios, `capture`, `locate` e `ui_gate` rodam o `node runner.mjs` **como o crewmate**, pelo helper de spawn, e não como o usuário crew ([#693](https://github.com/codeatlasdev/atlas/issues/693)). Assim, uma página explorada é um processo do próprio crewmate: no cgroup de memória dele, atrás da chain de egress dele, sem como ler o `secrets.json`, os logins ou a árvore de outro crewmate, nem os arquivos do hostd (a home do `atlas-crew` é 0700). Em detalhe:

- O helper inicia `node <runtime>/runner.mjs` e nada além de um engine: o `node` só é aceito com exatamente esse script, em `/usr/local/lib/atlas-crew/capture/`, que o crewmate não pode alterar.
- O runner lê a spec no stdin e imprime o relatório como a última linha da saída (o helper junta o stderr nela, e o Playwright avisa ali). Os arquivos dele vão para `<work>/.atlas/capture/<run>/` do crewmate, o único lugar que o hostd e o crewmate alcançam. O crewmate controla essa árvore, então o hostd lê cada arquivo que o relatório cita **dentro** dessa pasta, sem seguir link, copia para a sua própria pasta temporária e remove a pasta da execução; um caminho fora da pasta, um nome que sobe para fora dela e um link são recusados.
- **O proxy.** A página continua sendo carregada só pelo [proxy de captura](#um-usuário-linux-por-crewmate), que agora escuta em uma das portas 47640 a 47671 do loopback, que a chain de todo crewmate deixa passar (a chain bloqueia o resto do loopback). **O hostd abre e mantém as 32 portas enquanto roda** e empresta uma a cada captura, então nenhum crewmate consegue abrir uma (nem para conversar com outro crewmate pela exceção das chains, nem para ocupar todas e parar as capturas). O proxy atende só conexões feitas por um socket do crewmate para o qual foi iniciado (o `/proc/net/tcp` do kernel diz de quem é), então outro crewmate que conectar em uma porta recebe `403`. O uid é conferido no loop de accept, antes de a conexão ocupar uma vaga: a conexão de outro usuário recebe um `403` curto e é fechada com reset (nenhum socket em `TIME_WAIT` fica do lado do hostd), então uma enxurrada dela não toma as vagas da captura do próprio crewmate. Cada conexão tem 10 segundos para mandar o cabeçalho, no máximo 64 ao mesmo tempo por captura e 5 minutos de vida para um túnel; todas acabam junto com a captura, e o destino de um túnel é julgado de novo a cada 2 segundos pelas regras de então, então apertar o `egress` de um crewmate encerra seus túneis abertos em segundos. Os destinos de um nome negado também são consultados quando o pedido chega (guardados por 5 segundos), então um alias de um host negado é recusado mesmo com os endereços gravados defasados (um nome de DNS round-robin ou geográfico ainda pode dar ao hostd e ao alias endereços diferentes: o mesmo limite que a chain do firewall tem). As portas ficam dentro da faixa efêmera do Linux, então o `atlas crew install` grava `/etc/sysctl.d/60-atlas-crew-ports.conf` e aplica na hora: o valor é o que o kernel reserva agora mais `47640-47671` (sem repetição, faixas unidas), então as portas que o servidor reserva para outros programas continuam reservadas e uma segunda instalação não muda nada; o kernel nunca entrega uma das nossas a uma conexão. O `atlas crew uninstall` devolve só essa faixa e remove o arquivo. Um programa que instale o próprio `ip_local_reserved_ports` num arquivo que venha depois do nosso na ordem ainda pode trocar o valor no próximo boot: mantenha a faixa do proxy nele. A chain do firewall de todo crewmate começa descartando o TCP enviado dessas portas (o hostd é dono de todo listener legítimo ali, e um crewmate que abrisse uma sem escutar seria um canal para os outros). A unit do hostd ganha `LimitNOFILE=65536`. Uma porta que já está ocupada quando o hostd inicia (um processo de um crewmate sobreviveu ao hostd anterior) é procurada no `/proc/net/tcp`, em qualquer estado de socket, **só** para ler o uid do dono: se for um usuário de crewmate (`atlas-cm-<12 hex>`), o hostd pede ao helper de spawn que encerre os processos daquele usuário, como ao parar o crewmate, e abre a porta; nunca envia sinal a um pid lido de uma tabela de portas. Se for de outro dono (root, o usuário do próprio hostd, um uid desconhecido), nada é tocado, a auditoria registra `capture_port_taken {port, uid}` uma vez e essa porta não é usada até sumir; as outras portas atendem as capturas. Se ninguém for encontrado (um socket aberto com bind e sem listen não aparece na tabela), o bind é tentado de novo nas próximas capturas, 1 s, 2 s ... no máximo 30 s entre tentativas, então um socket perdido custa uma porta só enquanto existir (o tick de egress, a cada 30 s, também tenta). O que fica aberto: entre o hostd parar e iniciar de novo ninguém segura as portas (o serviço de provisionamento não passa descritores ao hostd, e o `atlas_core::ipc` não tem passagem de descritores), e a faixa reservada é o que impede o kernel de preencher esse intervalo.
- **O proxy aplica as regras de egress do crewmate.** Ele conecta com o uid do hostd, que nenhuma chain alcança, então julga todo destino público pelo que foi aplicado à chain do crewmate (a [seção egress](#egress-por-crewmate)): um host negado, a TCP 22 com `ssh` negado (um `CONNECT host:22` é uma conexão ssh) e qualquer porta que a política não abriu são recusados com o motivo, tanto para as requisições da própria página quanto para qualquer coisa que fale com o proxy (`curl -x 127.0.0.1:<porta>` durante uma captura). Sem um conjunto aplicado registrado para o crewmate (`<pasta do crewmate>/egress-applied.json`, gravado a cada aplicação) a captura é recusada: falha fechada. A mesma checagem vale para a URL antes de qualquer navegador iniciar.
- **O canário.** O runner inicia cada engine e carrega uma página de um servidor próprio em `127.0.0.1`, `localhost`, `[::1]` e `127.0.0.2`. Rodando como o usuário crew (sem chain) o proxy o recusa, então uma requisição que chega prova um desvio. Rodando como o crewmate ele é o servidor do próprio crewmate: o proxy o atende, a chain derruba uma conexão direta, então uma requisição que chega prova que o navegador usou o proxy, e nenhuma significa que não usou.
- **Um limite.** Um crewmate roda no máximo **2 capturas ao mesmo tempo** (`capture::limit::PER_CREWMATE`, `capture`, `locate` e `ui_gate` juntos); a terceira espera uma delas terminar em vez de falhar. O runner é interrompido após 300 s, com a árvore de processos dele.
- **O sandbox do Chromium** volta a ficar ligado: o runner inicia o Chromium com `chromiumSandbox: true` como o crewmate e só volta para `--no-sandbox` quando essa inicialização falha por falta de sandbox (namespaces de usuário desligados ou restritos: o `kernel.apparmor_restrict_unprivileged_userns=1` do Ubuntu 24.04 faz um Chromium sem perfil falhar assim, e `sysctl kernel.apparmor_restrict_unprivileged_userns=0` ou um perfil do AppArmor para o Chromium do Playwright o liga de novo). O relatório diz qual dos dois ele obteve (`sandbox: {chromium: true|false}`, no resultado da ferramenta), e um retorno ao modo sem sandbox é auditado como `capture_sandbox {chromium_sandbox: false, reason, required}`. Sem o sandbox, a página ainda é só um processo do próprio crewmate, que é o que o isolamento protege; o WebKit tem o dele.
  - **`capture_sandbox: required`** no arquivo de política do crew (`crew_policy_set {scope: "crew", rules, capture_sandbox: "required"}`; `preferred`, o padrão, é o comportamento acima; um arquivo do crew ilegível conta como `required`) transforma o retorno em erro: o runner é instruído a não voltar atrás e um relatório que diz que voltou é recusado, citando o sysctl e o perfil abaixo.
  - **Nenhum perfil do AppArmor é instalado.** No Ubuntu 24.04, um perfil que conceda `userns` ao Chromium do Playwright é a correção estreita, mas um perfil carregado como root com `apparmor_parser` não pode ser testado fora de um servidor assim, um perfil errado é uma mudança de segurança por si só, e o `atlas crew browsers install` não roda nada como root além de `apt-get` e `install -d`. O operador pode adicioná-lo: `profile atlas-crew-chromium /usr/local/lib/atlas-crew/capture/browsers/**/{chrome,chrome-headless-shell,headless_shell} flags=(unconfined) { userns, }` em `/etc/apparmor.d/atlas-crew-chromium` (com `abi <abi/4.0>,` antes), e `apparmor_parser -r` nele; ou definir `kernel.apparmor_restrict_unprivileged_userns=0`.
- Sem o helper (uma máquina de desenvolvimento) nada muda: o runner roda como o usuário do hostd, a partir de `<hostd dir>/capture/`.

## Localizar

"Aumente este botão" chega com uma captura de tela, não com o nome de um arquivo. A ferramenta `locate` transforma uma região de uma captura de tela nos arquivos a editar: ela lê a **página ao vivo** (as caixas dos elementos vêm do mesmo runner do Playwright de [Capturas](#capturas), com `dom: true`) e a **worktree**, nunca os pixels, então não há OCR nem palpite a partir da imagem.

```json
{"image": ".atlas/attachments/task9/shot.png", "rect": [235, 615, 170, 58], "url": "http://localhost:5173/pricing", "width": 1440}
```

| Campo | Significado |
|---|---|
| `image` | obrigatório. Caminho da captura de tela **dentro da worktree do crewmate**, onde os anexos de imagem são colocados (`.atlas/attachments/<task>/<name>`). Um caminho que resolve para fora da worktree (`..`, um caminho absoluto em outro lugar, um symlink para fora) é recusado |
| `url` | obrigatório. A página `http(s)` que a imagem mostra (um servidor de desenvolvimento no crew server serve). As caixas não podem vir de uma imagem, então sem isso a ferramenta avisa |
| `rect` | `[x, y, w, h]` em pixels da **imagem**. Omita para perguntar "o que é esta página": o landmark principal da página vem primeiro |
| `width` | largura do viewport para abrir a página. Padrão: a largura da própria imagem quando é 390 ou 1440 (as duas larguras padrão do `capture`), senão 1440. Um `rect` de uma imagem de outra largura (uma captura retina) é escalado para a página |

**O que faz**, em ordem: abre `url` no chromium em `width` (tema claro, página inteira) com `dom: true`; mantém os elementos cuja caixa **cruza** `rect` (a página inteira sem ele); ordena esses elementos; mapeia o caminho da URL e cada candidato para arquivos de código; responde.

**Ordenação.** Para um `rect`, a pontuação de um elemento é a média geométrica entre a fração do elemento que a região cobre e a fração da região que o elemento preenche, então um botão em volta do qual a região foi desenhada vence o container de página inteira que apenas o contém. Isso é multiplicado por uma *especificidade* (`data-testid` 1,0, role mais nome acessível 0,7, texto visível 0,4, nada 0,1) e aumentado em até 20% pela profundidade (um elemento mais fundo é uma resposta mais estreita). Sem `rect`, o landmark `<main>` / `role=main` vem primeiro, depois os maiores elementos com nome.

**Arquivos de rota** são encontrados casando os segmentos da URL com o caminho de cada arquivo da worktree (prefixos de monorepo como `apps/web/` funcionam; `node_modules`, `target`, `build`, pastas com ponto e symlinks não são lidos):

| Framework | Arquivos | Observações |
|---|---|---|
| SvelteKit | `src/routes/**/+page.svelte` | `[id]` é um segmento, `[...rest]` um ou mais, `[[lang]]` opcional, pastas `(group)` não fazem parte da URL |
| Next app router | `app/**/page.tsx` (também `.jsx`, `.ts`, `.js`, `.mdx`, e dentro de `src/`) | mesmas regras de segmento, pastas `@slot` não fazem parte da URL |
| Next pages router | `pages/**` (`index` é a própria pasta; `_app` e `pages/api/**` não são páginas) | |
| Flutter | `GoRoute(path: '/computers/:id')` em arquivos `.dart` | `:id` é um parâmetro; um caminho aninhado relativo (`settings`) casa com o fim da URL. Informado como `file:line` |

Um segmento estático vence um parâmetro que também casa (`/settings` sobre `/[tab]`). O **arquivo de componente** é o primeiro arquivo, além da rota, que contém o `data-testid` do candidato, senão o texto visível dele (3 caracteres ou mais); quando só o arquivo de rota o contém, essa é a resposta.

**Resposta.**

```json
{"url": "…", "width": 1440, "image_width": 1440, "ambiguous": false,
 "candidates": [{"route_file": "src/routes/pricing/+page.svelte", "component_file": "src/lib/PlanCard.svelte",
                 "selector": "[data-testid=\"buy-button\"]", "testid": "buy-button", "text": "Buy now", "score": 0.912}]}
```

No máximo 5 candidatos, o melhor primeiro. **`ambiguous: true` quando as duas maiores pontuações estão a menos de 10% uma da outra**, e a resposta então traz uma linha `next`; a descrição da ferramenta diz ao agente para usar `ask_user` com os candidatos (seletor e texto) como opções e só então editar, nunca escolher um. Um `rect` que não toca nenhum elemento, uma `url` que falha ao carregar e uma imagem fora da worktree são erros que o agente lê.

Ela precisa dos navegadores do capture ([Requisitos](#capturas)) e só funciona no painel de tarefa do próprio crewmate, já que lê os arquivos desse crewmate.

## UI gate

O `capture` olha uma página. A ferramenta `ui_gate` decide **quais** páginas uma mudança exige, lembra o que falhou e nunca deixa um bug de UI já corrigido voltar sem ser notado. Ela usa o `capture` por baixo, então precisa dos mesmos navegadores ([Capturas](#capturas)).

Um **cenário** é uma URL em uma matriz de engine x largura x tema (padrão: chromium + webkit, 390 + 1440 px, claro + escuro). Tem um id estável (12 dígitos hex da URL e de suas células ordenadas).

| Chamada | O que faz |
|---|---|
| `ui_gate {action: "run", base_url}` | planeja, captura e responde passou/falhou por cenário, com os nomes das capturas. `base_url` é onde o app é servido (`http://localhost:5173`); as rotas são juntadas a ele. Opcionais: `routes` (páginas a verificar no lugar das que o diff implica), `files` (arquivos alterados no lugar do diff do git), `force` (ignora o cache) |
| `ui_gate {action: "rerun_failed"}` | captura só os cenários que falharam da última vez nesta tarefa. Os que passaram mantêm o veredito e não são tocados |
| `ui_gate {action: "add_regression", url, note?, widths?, themes?, engines?}` | registra um bug de UI que o crewmate acabou de corrigir |

**O plano.** Os arquivos alterados são o diff da worktree (`atlas_core::affected::changed_files`: com commit desde o merge base com `origin/main`, mais os arquivos em staging, modificados e não rastreados). As rotas que eles tocam vêm do mesmo grafo da ferramenta MCP `atlas_affected`: o bloco `affected:` do `atlas.yaml` (um `command` de plugin, ou `rules` com `routes:`), senão nada. Para um crewmate que roda como o próprio usuário Linux, só as `rules` são usadas: o `command` do plugin é recusado (veja "Não coberto" na seção de isolamento). Cada rota vira um cenário da matriz padrão. **Toda regressão entra sempre**, qualquer que seja o conteúdo do diff. Uma rota que não é um caminho de página (um curinga, `GET /api`) é um erro que a nomeia, não uma página ignorada. Uma mudança que não toca nenhuma rota, em um projeto sem regressões, não planeja nada e passa.

```yaml
affected:
  rules:
    - match: ['src/routes/docs/**']
      routes: ['/docs']
```

**Resultados por tarefa.** O veredito de cada cenário (passou/falhou, nomes das capturas, os problemas encontrados) é salvo em `<crewmate dir>/ui-gate/<task id>/ui-gate.json` depois de cada cenário, então uma reinicialização, ou uma execução interrompida, ainda sabe o que falhou. As capturas ficam ao lado como `<scenario id>-<engine>-<width>-<theme>.png`.

**Cache.** O veredito de um cenário fica no [cache de tarefas](cli.md) (`~/.atlas/cache`, compartilhado com toda worktree e com o `atlas run --cache`), com chave formada pelo id do cenário, pelas verificações registradas e pelos bytes de todo arquivo do projeto que o git não ignora, edições não commitadas incluídas. Um cenário que já passou sobre os mesmos bytes é um **hit**: o runner não inicia e a resposta diz `"source": "cached"`. Só os que passam são salvos, então um cenário que falha é sempre capturado de novo; um hit cujas capturas já não estão na pasta da tarefa conta como miss. O cache não enxerga os dados do app em execução: passe `force: true` quando os dados por trás de uma página mudarem.

**Registro de regressões.** `.atlas/ui-regressions.json` no projeto:

```json
{ "regressions": [ { "url": "http://localhost:5173/pricing", "widths": [390], "themes": ["dark"], "note": "toggle clipped at 390" } ] }
```

`add_regression` grava o arquivo (o mesmo cenário de novo só atualiza a nota). **O crewmate faz commit do arquivo junto com a correção**, e é assim que toda outra worktree e todo outro crewmate repete o bug. Um arquivo que não é JSON válido, tem um campo desconhecido ou uma entrada que o `capture` recusaria é um erro que nomeia o arquivo e o que está errado; o gate nunca trata um registro ilegível como vazio, e o `add_regression` nunca sobrescreve um arquivo que não conseguiu ler. As regressões são salvas com a URL como foi escrita, então mantenha o `base_url` estável entre execuções (um servidor de desenvolvimento em outra porta é outro cenário).

**Critério para passar.** Um cenário passa quando toda combinação pedida foi capturada sem erro e nenhuma verificação registrada encontrou problema. As verificações são o ponto de extensão: implemente `crew::uigate::Check` (`fn name`, `fn run(combo, png) -> Result<Vec<Finding>, String>`) e registre em `uigate::check::registered()`. Há uma registrada, `ui-detectors`: os [detectores de UI](#detectores-de-ui-temporário) rodam em cada página durante a captura e um achado de severidade `error` reprova o cenário, informado por célula como `webkit/390px/dark: empty-band: 554 px of the page … hold no content`, com o seletor do elemento quando há um; um `warn` fica no arquivo de achados e não o reprova. Uma verificação que não consegue rodar reprova o cenário (um gate que não consegue olhar não pode passar: uma célula sem arquivo de achados, ou com um arquivo que não contém uma lista de achados, cai nesse caso), e os nomes das verificações registradas fazem parte da chave do cache, então adicionar um detector captura de novo o que passou sem ele.

## Detectores de UI (temporário)

> **Temporário.** Os detectores pertencem ao `@codeatlasdev/ui` ([codeatlasdev/ui#1290](https://github.com/codeatlasdev/ui/issues/1290), pedido pela [#215](https://github.com/codeatlasdev/atlas/issues/215)): o Atlas e todo app do kit devem compartilhar as mesmas regras. Esse pacote ainda não foi lançado, então `crates/atlas-host/src/crew/capture/detectors.mjs` é uma implementação local da API dele, escrita para ser removida. Tem os mesmos nomes e o mesmo `Finding`, e não depende de nenhum kit de componentes (o Atlas roda nos apps dos clientes).

```ts
type Finding = { detector: string; severity: "error" | "warn"; message: string; rect?: DOMRectInit; selector?: string };
detect(page: Page, opts?: { only?: string[] /* + any threshold below */ }): Promise<Finding[]>
```

`capture {checks: true}` e o UI gate rodam isso uma vez por célula, depois da captura de tela, e gravam `<cell>.findings.json`. Os detectores, com a heurística de cada um (eles preferem deixar passar um achado a gerar um falso: um gate que dá alarme falso é desligado):

| Detector | Falha (`error`) quando | Ajustes (padrão) |
|---|---|---|
| `empty-band` | um trecho da altura da página não tem conteúdo: texto, mídia, controles de formulário e caixas folha pintadas contam; um wrapper vazio ou uma caixa pintada que ocupa um terço da página não contam, e barras fixas são ignoradas. Uma página que termina antes do fim da tela não é uma faixa | `emptyBandPx` (490 em ≤ 500 px de largura), `emptyBandScreens` (0,6 da altura do viewport em telas mais largas) |
| `gutter` | em um viewport com largura ≤ `mobileMaxWidth`, texto (medido nas próprias caixas de linha), controles ou mídia ficam mais perto que `gutterPx` da borda esquerda ou direita. Uma imagem ou vídeo de sangria total pode encostar nela; o que está fora da tela (um carrossel, um drawer) é ignorado | `gutterPx` (12), `mobileMaxWidth` (500) |
| `sibling-overlap` | dois elementos filhos em fluxo do mesmo pai compartilham pelo menos `overlapMinPx2` px² e `overlapMinShare` da menor caixa. `absolute`, `fixed`, `sticky`, floats, diálogos, tooltips, menus, listboxes e popovers são overlays e são ignorados | `overlapMinPx2` (16), `overlapMinShare` (0,15) |
| `raw-text` | um título, botão, `role=button\|tab\|menuitem`, label, cabeçalho de tabela, legend ou summary é só um identificador: `snake_case`, `kebab-case` de duas ou mais palavras, um UUID ou um id hex de 16+ dígitos. Uma frase, uma palavra isolada ou qualquer coisa com espaço não é | nenhum |
| `action-hierarchy` | um grupo tem mais de uma ação **primária** visível e habilitada. Primária significa `data-variant`, `data-kind`, `data-intent`, `data-emphasis` ou `data-priority` igual a `primary`; ou um token de classe `primary`, `cta` ou terminado em `-primary`/`_primary`/`-cta`; ou um botão `type=submit` sem nenhum desses atributos. Um grupo é o `form`, `[role=group\|toolbar\|dialog]`, `dialog`, `.actions`, `.button-group`, `.btn-group`, `footer`, `nav`, `section`, `article` ou `header` mais próximo, senão o pai | nenhum |
| `cls` | as mudanças de layout sem entrada recente do usuário somam `clsError`; a partir de `clsWarn` é um `warn`. O achado nomeia o elemento que se moveu (`selector`) e onde ele está (`rect`). O Chromium informa as mudanças sozinho; o WebKit não, então o runner mede a mesma grandeza à mão (fração de impacto × fração de distância da maior caixa que se moveu, por frame) desde antes de a página carregar. Os dois engines concordam na fixture | `clsError` (0,1), `clsWarn` (0,02) |
| `focus-after-tap` | depois de focar um controle que faz algo (botão, `a[href="#…"]`, summary, `[tabindex]`, `role=button\|tab\|menuitem`) e ativá-lo com Enter, o foco está no body da página. Foco que vai para o que o controle abriu, ou o controle ser removido, não é problema. Links que navegariam para fora e botões de submit não são ativados. O pressionar de tecla, e não de ponteiro, é de propósito: o WebKit e o Safari tiram o foco do elemento ativo ao pressionar o ponteiro e nunca focam um botão, o que é coisa do engine e não da página | `tapMax` (6 controles) |

**Fixtures** (`crates/atlas-host/src/crew/capture/fixtures/`): `<detector>.fail.html` e `<detector>.fixed.html` para cada um, mais `clean.fixed.html`, uma página comum (navegação, hero, cards, um formulário com seu próprio primário) que precisa continuar limpa em 390 e 1440 px. O `cargo test -p atlas-host crew::capture` roda todas em chromium e webkit reais (ele pula, informando o motivo, em uma máquina sem node ou sem os navegadores): a página com falha deve dar um `error` do próprio detector e só dele, e a corrigida nada. `empty-band.fail.html` é a faixa de 490 px da #215.

**Plano de remoção**, quando o ui#1290 for lançado:

1. adicionar `@codeatlasdev/ui` ao `package.json`/`package-lock.json` da pasta capture (vizinho de `PLAYWRIGHT_VERSION` em `capture/mod.rs`), fixado como o Playwright;
2. no `runner.mjs`, trocar `import { detect, observeShifts } from "./detectors.mjs"` pelo import do pacote (a API é a mesma: `detect(page, opts)` e o init script que registra as mudanças); o arquivo de achados, o lado Rust (`capture/detectors.rs`, `uigate/check.rs`) e os testes não mudam;
3. excluir `detectors.mjs`, `DETECTORS_MJS` (`capture/mod.rs`), a linha dele em `atlas crew browsers install` e `status` (`atlas-cli/src/commands/crew/browsers.rs`) e o enquadramento "temporário" desta seção;
4. manter `fixtures/` e o teste real como a aceitação do pacote no Atlas (movê-los para o upstream se o ui#1290 quiser).

Até lá, um limite que precisa mudar muda em `detectors.mjs` e é informado no ui#1290 para o pacote receber o mesmo.

## Modelo de segurança

- **Usuário dedicado.** O usuário do crew (`atlas-crew`, ou o `atlas-bot` reaproveitado) não tem sudo; escreve só na própria home e no que os agentes criam em `workdir`.
- **Proteções do systemd.** `NoNewPrivileges=true`, `ProtectSystem=strict`, `ProtectHome=read-only` com `ReadWritePaths=<crew home>`, `PrivateTmp=true`, `ProtectKernelTunables=true`, `ProtectControlGroups=true`, `RestrictSUIDSGID=true`, `MemoryMax=80%`, `TasksMax=4096` ([a unit](#a-unit-do-systemd)). Com o helper instalado, cada crewmate tem o próprio usuário ([abaixo](#um-usuário-linux-por-crewmate)); sem ele, os crewmates ainda compartilham o usuário do crew.
- **Um usuário Linux por crewmate** ([detalhes](#um-usuário-linux-por-crewmate)). Cada crewmate roda como `atlas-cm-<id>`: os outros não conseguem ler o `secrets.json`, os logins nem o checkout dele, e uma política de saída de rede limita onde ele se conecta. Só vale em um servidor em que o `atlas crew install` configurou o helper; senão todos os crewmates compartilham o usuário do crew como antes.
- **Chave SSH restrita.** O `atlas crew install` acrescenta a sua chave só ao `authorized_keys` do usuário do crew, nunca ao do usuário admin.
- **sudo uma vez.** A instalação e a desinstalação precisam de sudo; o serviço em execução nunca. A senha do sudo, quando o Desktop a passa, vem por stdin e é descartada depois que o cache de credenciais é preenchido.
- **Nenhum código npm como root.** O `atlas crew browsers install` roda o `npm ci` (de um lock embutido no atlas, com integridade verificada), o download dos navegadores e o relatório de dependências do Playwright como o usuário do crew. Só um comando roda como root: `apt-get install -y --no-install-recommends <names>`, que o atlas monta sozinho a partir de nomes de pacote que casaram com `^[a-z0-9][a-z0-9.+-]*$` no relatório; qualquer outra coisa no relatório é um erro e nada roda como root. Veja [Capturas](#capturas).
- **Segredos.** Os segredos de cada crewmate ficam em `<crewmate dir>/secrets.json` (modo 0600), são injetados como variáveis de ambiente só no agente desse crewmate e nunca são devolvidos em nenhuma resposta. Terminais e segredos nunca são repassados a um celular.
- **Auditoria.** Todo crewmate tem um log só de acréscimo, escrito pelo hostd e nunca pelo agente: cada chamada de ferramenta que o agente informa (nome completo da ferramenta e entrada, não o passo de 80 caracteres), cada aprovação pedida e como terminou (`allow`, `deny` ou `timeout`, e quem respondeu: `desktop`, `phone:<node id>`, `telegram:<chat id>` ou `none`), o ciclo de vida da tarefa e as mudanças no modo de aprovação, nos triggers, no projeto, no engine e nos segredos (o nome de um segredo, nunca o valor). Veja [Auditoria](#auditoria).
- **A voz fica nas suas máquinas.** O [ditado](#ditado) reconhece a fala com um whisper.cpp fixado e conferido por hash, compilado no crew server; o áudio é apagado quando o texto é gerado (e após 10 minutos se um envio for abandonado), a chave de um engine hospedado opcional nunca sai dos segredos do crew, e um engine que falha nunca é repetido em outro.
- **Nenhum servidor da CodeAtlas.** A única chamada de saída opcional é o relay de push (só o tipo). Detalhes: [PRIVACY.md](https://github.com/codeatlasdev/atlas/blob/main/PRIVACY.md).

## Auditoria

O que um crewmate fez e quem decidiu o quê, salvo no crew server em `<crewmate dir>/audit.jsonl` (modo 0600, um objeto JSON por linha: `seq`, `ts`, `kind`, `crewmate_id`, mais os campos do tipo). Eventos do crew inteiro (um crewmate criado ou excluído, um grupo criado, atualizado ou excluído, o crew pausado ou retomado) vão para `<hostd dir>/crew-audit.jsonl`, que sobrevive a um crewmate excluído.

| `kind` | Escrito quando | Campos |
|---|---|---|
| `tool_call` | o agente informa uma chamada de ferramenta (agentes de terminal e engines headless igualmente) | `task_id`, `tool_name`, `tool_input`, `result_digest` (SHA-256 do que a ferramenta imprimiu, quando era conhecido ao gravar a linha: engines headless e um hook que informa a saída; a saída em si nunca é guardada) |
| `tool_result` | o omp, num terminal, informa o que uma ferramenta imprimiu à parte da chamada (`tool_execution_end`) | `task_id`, `tool_name`, `result_digest`, `is_error` |
| `approval_asked` | uma chamada fica retida para uma pessoa | `task_id`, `req`, `tool_name`, `tool_input`, `rail` (o que forçou a pergunta, se foi uma barreira), `rule`, `action_hash`, `expires_at`, `reasked_after_restart` e `reasked_of` (uma chamada que um reinício interrompeu, perguntada de novo) |
| `approval_decision` | **toda** decisão sobre uma chamada de um crewmate que consegue perguntar, quem quer que a tome | `task_id`, `req` (chamadas retidas), `tool`, `tool_input`, `decision` (`allow`/`deny`), `source` (`mode`, `grant`, `person`, `rail`, `policy`, `timeout`), `actor` ([quem decidiu](#quem-decidiu)), `device`, `wait_ms`, `rail`, `rule` (a regra de política que decidiu ou reteve a chamada), `hash_bound` (resposta de uma pessoa: `true` quando citou a chamada para a qual foi dada, `false` quando não citou, para que uma resposta sem vínculo apareça), `comment` |
| `approval_mode_changed` | o modo de um crewmate foi trocado (ou o Bypass foi retirado do crew) | `from`, `to`, `device`, `actor` |
| `task_queued`, `task_started`, `task_finished` | ciclo de vida da tarefa | `task_id`, `source`, `prompt`; `state`, `error` e, em um fim silencioso, `outcome` no fim |
| `config_changed` | modo, engine, projeto, agente, nome, tamanho do role, respostas curtas, triggers, rotinas (uma mudança de política também diz `delegation_changed`) | `field`, `from`, `to` (os tokens de webhook ficam de fora) |
| `knowledge_added` | um registro foi escrito: por um agente (no log do crewmate) ou pelo dono | `id`, `scope`, `task_id` (do agente), `status`, `tainted`, `bytes`, `sha`, `actor` (o texto nunca vai para a auditoria) |
| `knowledge_refused` | um `knowledge_add` ou `knowledge_retract` de agente foi recusado | `scope`, `task_id`, `reason` (`policy`, `scope`, `full`, `pending`, `rate`, `empty`, `too_long`, `io`) |
| `knowledge_changed` | um registro foi aprovado, retirado, restaurado, reescrito ou excluído (log do crew), ou um agente retirou o seu | `id`, `scope`, `action` (`approve`, `retract`, `restore`, `update`, `delete`, `agent_retract`, `writer_removed`), `rev`, `sha`, `actor`, `task_id` (do agente) |
| `knowledge_injected` | uma tarefa começou com registros no prompt | `task_id`, `ids`, `bytes`, `dropped` |
| `knowledge_policy_changed` | a política de escrita mudou | `before`, `after`, `actor` |
| `task_refused` | as proteções recusaram uma tarefa concluída | `task_id`, `reasons` |
| `trigger_skipped` | o portão não iniciou uma tarefa para um evento ([Um portão na frente de cada início](#um-portão-na-frente-de-cada-início)) | `trigger_id`, `reason` (`duplicate`, `cooldown`, `rate`, `missed`, `budget`, `cap`, `repo_outside_group`) e o que decidiu |
| `task_dropped` | um início automático foi descartado porque a fila do crewmate estava cheia | `trigger_id`, `source` (`schedule`, `interval`, `webhook`, `github`, `file`, `service`, `chain`), `cap`, `queued` |
| `file_watch_replay_truncated` | a reinicialização de uma automação de arquivo, após uma edição, parou de procurar arquivos alterados no limite de 20.000 entradas | `trigger_id`, `path`, `scanned` |
| `chain_refused` | uma automação "Após o crewmate" não foi disparada porque o crewmate dela já estava na cadeia | `trigger_id`, `from_crewmate`, `from_task`, `chain` |
| `delegation` | um crewmate delegou trabalho ([Delegação](#delegação)) | `task_id` (a filha), `from_task`, `to_crewmate`, `depth`, `wait`, `held`, `rule`, `tainted`, `budget` |
| `delegation_refused` | uma delegação foi recusada, no crewmate que delegava | `from_task`, `to`, `reason` (`depth`, `cycle`, `policy`, `rate`, `budget`, `queue_full`, `waiting`, `no_engine`) e os números desse motivo |
| `delegation_rules_removed` | um crewmate foi excluído e as regras de delegação que o citam saíram (auditoria do crew) | `crewmate`, `rules` (os ids delas) |
| `delegation_decided` | o dono respondeu a uma delegação retida, no destinatário | `task_id`, `from_crewmate`, `decision` (`allow`, `deny`), `by`, `actor` |
| `refusal_overridden` | o dono do crew server aceitou o trabalho recusado | `task_id` |
| `capture_sandbox` | o Chromium de uma captura iniciou sem o sandbox dele | `chromium_sandbox` (`false`), `reason`, `required` (a política do crew), `refused` (`true` quando a política exigia o sandbox e a captura foi recusada por isso) |
| `egress_applied` | as [regras de egress](#egress-por-crewmate) de um crewmate foram gravadas e o conjunto difere do anterior (mudança de política, início de tarefa, renovação) | `ssh`, `hosts` (`{nome: [endereços]}`), `ports`, `unresolved` (nomes que não resolveram desta vez), `why` (`policy`, `task`, `refresh`) |
| `leftover_saved` | uma tarefa começou e achou mudanças ou commits que a anterior deixou na árvore: foram commitados num branch | `task_id` (a nova tarefa), `branch` (`crew/<id do crewmate>/leftover-<id da tarefa>`), `left_by` (a tarefa que os deixou) |
| `project_prepare_failed` | o checkout do projeto de uma tarefa falhou antes de o agente começar (um clone incompleto é removido, então a próxima tarefa clona de novo) | `task_id`, `error` (o que fazer está na mensagem) |
| `leftover_pruned` | uma tarefa começou e um branch de sobras não era mais mantido (30 dias e a tarefa terminada, ou além dos 50 mais recentes do crewmate): foi apagado | `task_id` (a tarefa que o deixou), `branch` |
| `task_branch_delete_failed` | uma tarefa que rodou em um worktree próprio terminou e um branch dela (`atlas/<id do crewmate>/task-<id da tarefa>/<base>`) não pôde ser apagado (um lock antigo, um nome que o spawn helper recusa); o fim da tarefa é um sucesso mesmo assim | `task_id`, `branch`, `error` |
| `task_unproven_ui` | uma tarefa `ui` terminou sem duas capturas do agente | `task_id`, `reason`, `captures` |
| `policy_template_applied` | o hostd gravou o arquivo de política de um projeto a partir de um perfil inicial, quando o projeto foi dado a um crewmate ou quando começou uma tarefa de um crewmate que o tem (nível do crew) | `project`, `template`, `crewmate_id` |
| `profile_blocked` | uma tarefa não começou: o `.atlas/crew.yaml` do projeto não pode ser usado, ou falta um programa do `toolchain` | `task_id`, `code` (`profile_invalid`, `toolchain_missing`, `profile_gate_queued`), `error`, `tools` (`[{tool, command}]`), `rust` (`{file, channel, toolchain, components, targets, fix}`: o que o pin do projeto não tem na pasta Rust compartilhada) ou `gate` |
| `profile_overridden` | o dono respondeu "Aceitar mesmo assim" nesse card | `task_id`, `code` |
| `toolchain_synced` | `atlas crew toolchain sync` instalou uma toolchain Rust na pasta compartilhada (nível do crew; só conexões do dono) | `channel`, `components`, `targets`, `origin` |
| `profile_rule_ignored` | o perfil de uma tarefa tentou permitir algo (uma regra `allow`): não tem efeito | `task_id`, `rule`, `list`, `reason` |
| `project_profile_changed` | uma tarefa pronta alterou o `.atlas/crew.yaml` no próprio trabalho | `task_id`, `status` (`added`, `changed`, `deleted`), `fields` |
| `devenv_call` | o agente iniciou ou parou um serviço da worktree da tarefa (um serviço que o perfil lista) | `task_id`, `tool`, `service` |
| `devenv_denied` | uma ferramenta de projeto foi recusada: sem perfil, sem serviços listados ou um serviço que o perfil não lista | `task_id`, `tool`, `service`, `reason` |
| `devenv_stop_failed` | o `atlas down` falhou quando uma tarefa terminou ou quando o hostd iniciou | `task_id`, `error` |
| `gate_run` | a ferramenta `gate` rodou o gate do perfil | `task_id`, `command`, `exit_code`, `heavy` |
| `engine_mcp_not_exclusive` | o binário omp de um crewmate não tem `--only-mcp` (uma vez por binário) | `engine`, `version`, `minimum`, `reason`, `code` |
| `engine_mcp_refused` | uma tarefa que não é do dono ficou parada por causa disso | `task_id`, `engine`, `origin`, `version`, `code` |
| `engine_mcp_overridden` | o dono respondeu Aceitar mesmo assim nesse card | `task_id`, `engine`, `origin` |
| `secret_set` | `crewmate_secret_set` | `name` |
| `memory_changed` | o `memory.md` mudou: o `crewmate_memory_set` do dono, ou uma tarefa cujo fim encontra o arquivo diferente do que o hostd viu por último | `bytes`, `sha` (SHA-256 do arquivo; o texto nunca vai para a auditoria), `actor`, `task_id` quando uma tarefa o escreveu, `task_ids` quando tarefas do crewmate rodaram lado a lado (todas: qualquer uma pode ter escrito), `unattributed: true` quando o hostd não tinha um digest anterior para comparar (a linha diz que a memória tinha conteúdo nesse momento, não que a tarefa a escreveu) |
| `profile_changed` | o `name` ou o `role` do crewmate mudou: pelo agente (`set_profile`) ou pelo dono (`crewmate_update`) | `fields` (`name`, `role`), `by` (um [actor](#quem-decidiu)) |
| `engine_login_started` | o `crew_engine_login` abriu um terminal de login (nunca as teclas digitadas); no nível do crew quando nenhum crewmate foi nomeado | `engine`, `by` (quem pediu) |
| `audit_gap` (nível do crew) | o hub de agentes descartou eventos sob carga | `dropped` |

Tipos no nível do crew: `crewmate_created`, `crewmate_deleted`, `group_created`, `group_updated`, `group_deleted`, `paused`, `resumed`, `audit_gap`.

<a id="quem-decidiu"></a>**Quem decidiu.** Um só formato nomeia quem decidiu em todo registro que precisa dizer isso: o `actor` de uma linha de auditoria e, num registro de aprovação, `decided_by`: `{kind, id, device?}`. O hostd não tem diretório de usuários (um computador, um dono, e todo canal que pode responder é do dono), então uma pessoa é sempre `id: "owner"` e o canal usado é o `device`:

| `kind` | `id` | `device` |
|---|---|---|
| `person` | `owner` | o canal: `desktop`, `phone:<node id>`, `telegram:<chat id>` |
| `policy` | o id da regra (`default.destructive`) que decidiu sozinha | nenhum |
| `system` | o que decidiu: `mode`, `grant`, `rail` ou `restart` (uma espera que morreu com um reinício do hostd) | quem configurou, quando se sabe (um modo que uma pessoa trocou) |
| `timeout` | `timeout` | nenhum |
| `agent` | o id do crewmate: uma ação dele mesmo (sua memória, seu perfil) | nenhum |

Uma chamada retida que uma pessoa respondeu sob uma regra de política tem a pessoa como `actor` e a regra em `rule`. Linhas escritas antes de existir o `actor` têm só `device`.

**Quem respondeu.** `device` é `desktop` para qualquer cliente no socket do servidor, o que inclui a CLI. Um celular é `phone:<node id>`, conectado direto a um hostd ou pelo relay do Mac a um crew server (o Mac diz ao crew server de quem é o comando que repassa; só se acredita numa conexão que é o relay do Mac); o Telegram é `telegram:<chat id>`. Uma chamada que um modo ou uma permissão da tarefa liberou não tem `device` (a troca de modo que decidiu uma chamada em espera nomeia quem trocou).

**Remoção de segredos.** Os valores dos segredos do crewmate e o token do hook são trocados por `[secret:NAME]` / `[secret:hook_token]` antes de qualquer gravação (os segredos são lidos a cada gravação, então um definido há um minuto também é coberto; valores com menos de 4 caracteres não são tratados como segredos). Uma string com mais de 8 KiB é cortada com um marcador que diz quantos bytes havia.

**Limites.** Um arquivo é rotacionado em 1 MiB (`audit.jsonl.1` … `.4`); o mais antigo de cinco não é apagado: é compactado, fora do caminho da gravação, num gzip próprio com o nome da sua primeira entrada (`audit.jsonl.<primeiro seq>.gz`, `crew-audit.jsonl.<primeiro seq>.gz` para o log do crew inteiro), gravado com nome temporário e renomeado, então uma queda deixa um arquivo completo ou nenhum e um arquivo ruim custa só a si mesmo. Os 100 arquivos mais recentes são mantidos (cerca de 100 MiB de log, um décimo disso em disco); os mais antigos são apagados. Os arquivos ativos ficam em cerca de 5 MiB, mais no máximo um arquivo rotacionado por log esperando o seu arquivamento: uma rotação que encontra o arquivamento anterior do seu log inacabado é adiada (o arquivo ativo passa de 1 MiB por um instante e a próxima linha tenta de novo), então uma rajada não os acumula e nenhum escritor espera por um arquivamento, do próprio log ou de outro crewmate. Se um arquivo não pode ser gravado, a falha vai para o log, a auditoria continua e o arquivo espera a próxima rotação para tentar de novo. O `crewmate_audit` lê os arquivos ativos; os arquivos compactados servem para investigações (`zcat`). As linhas de aprovação (`approval_*`) e as mudanças de política são gravadas em disco antes de a decisão valer. Uma linha que não pode ser gravada vai para o log (`atlas crew logs`), nunca é ignorada em silêncio. Se o hub de agentes descarta eventos sob carga, uma entrada `audit_gap` avisa.

Leia com `crewmate_audit` e `crew_audit` (escopo `read` do Mobile); o Atlas Desktop mostra o log nas configurações de um crewmate → **Auditoria** (filtre por chamadas de ferramenta, aprovações, tarefas ou configurações; copie uma entrada ou tudo o que está na tela). O Atlas Mobile também tem uma: o perfil de um crewmate → **Audit** e as opções da aba Crew → **Crew audit** listam as 200 entradas mais recentes (escopo `read`); a de um crewmate pode ser filtrada por Tool calls, Approvals, Tasks ou Settings, a do crew inteiro não tem filtro, e tocar em uma entrada abre o registro inteiro com **Copy**.

## Solução de problemas

| Sintoma | Causa e solução |
|---|---|
| Os comandos `crewmate_*` respondem `this computer is not a crew server (atlas crew install)` | O hostd roda sem `ATLAS_CREW_HOST=1`. A unit define essa variável; não rode `atlas hostd` à mão em um crew server |
| `info.caps` não tem `"crew"` | mesma causa; os clientes verificam isso antes de mostrar a interface do Crew |
| `atlas crew install` para com `a unidade <unit> está mascarada no servidor e o Atlas não conseguiu desmascará-la` | A unit é um symlink para `/dev/null` (`systemctl mask`) e o `sudo systemctl unmask` da instalação foi recusado. Rode no servidor o comando que ele exibe (`sudo systemctl unmask <unit>`) e depois rode a instalação de novo. Quando o unmask funciona, a própria instalação o faz e informa `A unidade <unit> estava mascarada: o Atlas a desmascarou e gravou a unidade real` |
| O prompt de aprovação é negado na hora | ninguém pode responder agora: nenhum cliente desktop ou celular conectado e nenhum chat do Telegram vinculado ([Aprovações](#aprovações)) |
| Um crewmate `ask` nunca pergunta | confira se a aprovação dele é mesmo `ask` (uma tarefa do GitHub ou de webhook também pergunta, veja [Automações](#automações)) e se alguém pode responder ([Aprovações](#aprovações)). Os engines `codex` e `opencode` não conseguem perguntar, então `ask` é recusado para eles |
| `Não foi possível conectar a … por SSH` | o próprio SSH falhou (conexão recusada, timeout, chave rejeitada), não o sistema operacional do servidor; corrija o SSH primeiro |
| `O sudo em … pede senha` | conceda sudo sem senha, ou rode a instalação pelo Atlas Desktop (ele envia a senha a cada chamada privilegiada, e assim o cache de sudo por terminal do Ubuntu não a perde) |
| A desinstalação diz que um usuário do crew ainda está em uso | a desinstalação verifica antes e não removeu nada: feche o Atlas Desktop e qualquer sessão ssh ou processo rodando como o usuário do crew, e rode de novo |
| A desinstalação diz que precisa de uma decisão | sem terminal e sem `--yes`: rode em um terminal, ou passe `--yes` depois de `atlas crew export` |
| A exportação ou a importação diz que o atlas do servidor é antigo demais | `atlas crew install <ssh-target>` atualiza o binário do servidor; depois tente novamente |
| Uma primeira tarefa mostra `Baixando <repo>…` (no Atlas Mobile, `Downloading <repo>…`) | o projeto é clonado antes de a tarefa começar; uma pasta inexistente é recusada quando você a define |
| Comando antigo `atlas bot` em um script | continua funcionando; passe para `atlas crew` quando puder |

### Falha ao adicionar um crew server

O formulário do Atlas Desktop diz o que falhou e traz um link para cá; as mesmas linhas valem para `atlas crew install`.

| O que a tela diz | Causa e solução |
|---|---|
| O servidor **recusou a chave** `<path>` | o servidor não tem essa chave em `~/.ssh/authorized_keys`. Entre uma vez com o método **Senha** (o Atlas adiciona a chave), escolha outra chave ou adicione você mesmo a chave pública. Uma chave com passphrase precisa estar carregada antes no `ssh-agent` |
| Este servidor **não aceita senhas** | o `sshd` lista só `publickey`. Use o método **Chave SSH**; alguém com acesso precisa adicionar antes a chave pública deste computador |
| O servidor não aceitou essa senha | senha errada (Caps Lock ativado?). A senha é usada uma vez e nunca é armazenada |
| Este usuário **precisa de senha para o sudo** | a instalação precisa de sudo. Digite a senha do sudo quando o formulário pedir (ela vale só para esta instalação) ou conceda sudo sem senha |
| `Failed to enable unit … is masked` (#518) | o `atlas-crew.service` está mascarado (um symlink para `/dev/null`). A CLI exibe a correção: `sudo systemctl unmask atlas-crew.service` no servidor, depois tente novamente |
| Sem **systemd** (`O systemd não está rodando como PID 1`) | o servidor é um container ou usa OpenRC/runit. Um crew server precisa de um host com systemd |
| O **cliente OpenSSH** não está instalado (Windows) | Configurações → Sistema → Recursos opcionais → Adicionar um recurso → Cliente OpenSSH, ou `Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0` em um PowerShell como administrador |
| A identidade do servidor mudou (verificação da **host key** falhou) | o servidor foi reinstalado, ou há alguém no meio da conexão. Se era esperado, esqueça a chave antiga: `ssh-keygen -R <host>`, depois tente novamente |
| Não foi possível conectar a `<host>` / `<host>` não respondeu / O endereço `<host>` não existe | confira o endereço e a porta, se o `sshd` está rodando, firewalls e VPNs |

Logs: `atlas crew logs <ssh-target> -f`. Estado: `atlas crew status <ssh-target>`.

## Aparência do crewmate

Todo crewmate é um personagem animado construído a partir do globo do Atlas: ele pisca, olha ao redor, respira, pula quando precisa de você e cochila quando está offline. Você escolhe a aparência em **Personalizar visual** (diálogo de novo crewmate, ou clique no avatar dele nas configurações). Fonte da verdade: `apps/desktop/src/lib/crew/look.ts`.

Layout do editor: uma prévia grande ao vivo que dá um pulo a cada escolha, botões de estado da prévia, **Sortear** (todas as linhas de uma vez, animado, sem corte seco), **Kits de função** e depois uma linha por parte. Cada linha mostra o rótulo e o nome escolhido; as opções ficam coloridas quando selecionadas; a primeira opção de cada linha é **Nenhum** ou **Nenhuma**, exceto em Cor. Cada escolha entra animada (o chapéu cai com um quique, a roupa surge numa transição, a ferramenta é jogada na mão, os óculos encaixam).

| Linha | Opções | Padrão |
|---|---|---|
| Cor | 9 amostras (azul do Atlas `#3d5bff` primeiro) mais um hex personalizado | escolha estável a partir do id do crewmate |
| Olhos | Redondos, Pontos, Felizes, Viseira, Ciclope, Sonolentos | Redondos |
| Chapéu | Nenhum, Chapéu de palha, Boné, Gorro, Cartola, Coroa, Chapéu de festa, Chapéu de mago, Fones de ouvido, Antena, Bicórnio com mapa, Bandana | Chapéu de palha |
| Ferramenta (mão direita) | Nenhuma, Bússola, Luneta, Chave inglesa, Pena, Lupa, Megafone, Alfinete de mapa, Lanterna | Nenhuma |
| Roupa | Nenhuma, Cachecol, Casaco de capitão, Avental de ferramentas, Bolsa a tiracolo, Gravata | Nenhuma |
| Rosto | Nenhum, Tapa-olho, Monóculo, Óculos, Óculos de sol, Óculos de proteção | Nenhum |

- **Chapéu de palha** (padrão): aba larga e reta, textura trançada, uma faixa na cor de destaque do crewmate (nunca vermelha), um arco fino de meridiano do globo na copa, uma leve inclinação com uma animação secundária de repouso na ponta da aba. Escala de 24 a 140 px.
- **Kits de função** definem chapéu, ferramenta, roupa e óculos com um clique e mantêm a cor e os olhos: Capitão, Vendas, Revisor, Vigia, Escriba, Faroleiro.
- Ferramentas e roupas são desenhadas a partir de 40 px; os ícones de lista continuam só com o rosto. Os óculos acompanham o olhar em qualquer tamanho. Enquanto trabalha, cada ferramenta tem o próprio gesto (a chave inglesa gira, a pena rabisca, a luneta varre), movido por um sistema de molas (`rig.ts`). Prévia: `/crew-demo` em dev.
- Aparências salvas e remotas não são confiáveis: o `normalizeLook` mantém cada campo válido e troca cada campo inválido pelo padrão daquele crewmate. O catálogo fica nos clientes, então um id desconhecido aparece como o padrão.
- O hostd guarda a aparência no crew server e devolve todos os campos em `crewmate_list` (`color` como `#rrggbb`; `eyes`, `hat`, `tool`, `outfit`, `face` como `[a-z0-9_-]`, de 1 a 24 caracteres), então uma aparência escolhida em um cliente aparece em todos eles.

## Teste end-to-end em systemd real

O `crates/atlas-cli/tests/crew_install.rs` roda `atlas crew install` contra um servidor simulado (`ssh`, `sudo` e `systemctl` falsos), o que fixa o que a CLI envia. Ele não mostra se as units sobem, se `useradd` e `nft` fazem o que os scripts esperam, nem se uma tarefa cancelada não deixa nenhum processo para trás. O `scripts/crew-e2e.sh` mostra, em um Linux com systemd de verdade, e o workflow `.github/workflows/crew-e2e.yml` o executa (à mão, toda noite, em pull requests que mexem em `crates/atlas-host/src/crew/**`, `crates/atlas-cli/src/commands/crew/**` ou no próprio teste, e como workflow reutilizável do `release.yml`).

O servidor é um container Ubuntu 24.04 privilegiado, com systemd como PID 1 e sshd em uma porta fora do padrão (`scripts/crew-e2e/Dockerfile`: sudo, curl, tar, git, nftables, um usuário admin com sudo sem senha, nada do Atlas). O cliente é a CLI `atlas` compilada a partir do commit, mais o protocolo do próprio hostd por um túnel de socket `ssh -L` como o usuário do crew, o mesmo caminho do Atlas Desktop. O único item falso é o agente: o `scripts/crew-e2e/fake-claude.sh` faz o papel do `claude` em `/usr/local/lib/atlas-crew/engines` e imprime o resultado JSON que o módulo engine lê, então não precisa de chave de API. Em ordem:

| Etapa | Verifica |
|---|---|
| `atlas crew install --port … --yes --binary` (duas vezes) | informa que o crew server está pronto; `atlas-crew.service` e os dois sockets auxiliares estão ativos; `atlas.prev` existe depois da segunda execução; `atlas crew status` diz que está atualizado; a chave de quem chama permite entrar por ssh como `atlas-crew`; o hostd responde `info` com a capability `crew` |
| um crewmate e uma tarefa | o crewmate recebe o próprio usuário Linux e a própria pasta de trabalho; a tarefa termina `done` com o resultado do engine falso, timestamps e sem erro; o resultado está em `tasks.jsonl` e o log de auditoria não está vazio |
| um engine que sai com código 1 | a tarefa termina `failed` com um erro |
| uma tarefa travada, `crewmate_cancel` | o processo filho do engine (`sleep`) roda como o usuário do crewmate, depois a tarefa fica `cancelled` e nenhum processo da sua árvore sobra (#290) |
| uma tarefa travada, `atlas crew pause` | a tarefa fica `cancelled` com o erro `paused` e a árvore dela desaparece; uma tarefa enviada nesse meio-tempo continua `queued`; depois de `atlas crew resume`, ela roda até `done` |
| `systemctl restart atlas-crew` no meio de uma tarefa | a tarefa termina `done`, marcada como `resumed` com um reinício, e a execução que o reinício cortou não fica rodando (#199) |
| egress por crewmate (só root) | com dois endereços de aparência pública no loopback do servidor, um crewmate cuja política nega SSH não abre TCP 22 nem alcança um host negado (por nome), enquanto outro crewmate alcança os dois; as regras sobrevivem a um reinício do serviço de provisionamento; um gatilho automático nega SSH por padrão |
| o proxy de captura e seus limites (só root) | uma captura do host negado e da porta 22 é recusada; pelo proxy do próprio A, um `CONNECT :22` e um CONNECT ao host negado recebem `403` enquanto um host permitido conecta; nenhum crewmate abre uma porta do proxy (47640-47671); três capturas paralelas de um crewmate rodam no máximo duas juntas |
| o runner de captura como o crewmate (só root) | um runner de teste iniciado pelo helper roda com o uid do crewmate, não lê o `secrets.json` de outro crewmate, está na folha de memória dele, carrega a página do próprio crewmate pelo proxy e não conecta direto ao loopback; outro crewmate é recusado nesse proxy; nada fica na árvore do crewmate |
| um Chromium de verdade (só root) | o `atlas crew browsers install` roda como o produto o roda (Node 22 na imagem, as listas do apt mantidas como em uma VPS, os browsers do Playwright em cache no CI pela versão fixada) e troca o runner de teste pelo `runner.mjs` real; depois, uma captura de uma página do servidor loopback do próprio crewmate cujo script tenta `fetch` e XHR do `secrets.json` de outro crewmate (o do crew store e o de `/var/lib/atlas-cm/<id>/`) e do `memory.md`: todo processo do Chromium roda com o uid do crewmate e a página não lê nada; um Chromium iniciado à mão como o crewmate mostra o próprio arquivo `file://` e recebe `ERR_ACCESS_DENIED` no `secrets.json` do outro. O sandbox é verificado pelo relatório da ferramenta, pelas flags `--no-sandbox` e pelo modo seccomp do renderer e, quando o kernel do Ubuntu 24.04 o recusa, o fallback é auditado uma vez como `capture_sandbox {chromium_sandbox: false}` e uma captura sob `capture_sandbox: required` falha com a mensagem da política e o ajuste do sysctl, sem screenshot e sem browser sobrando, e é auditada uma vez com `refused: true` (#948) |
| `atlas crew export`, depois `atlas crew uninstall` | o arquivo exportado começa com `manifest.json` e contém o crewmate e o histórico dele, sem `secrets.json`; a desinstalação sem terminal e sem `--yes` recusa e não muda nada; com `--yes` ela informa o que excluiu e não deixa usuário, grupo, unit, arquivo, socket, tabela de firewall nem processo do crew server |

Qualquer verificação que falhe faz o job falhar. O journal do servidor, o `hostd.log`, a lista de processos, o ruleset do `nft` e os arquivos dos crewmates são enviados como o artefato `crew-e2e-server-logs`, inclusive em caso de falha. Localmente você precisa de docker, ssh, jq e python3: `cargo build -p atlas-cli && scripts/crew-e2e.sh` (`CREW_E2E_KEEP=1` deixa o container no ar para você investigar). O teste nunca toca em `~/.ssh/config`: o ssh roda por um shim que adiciona a própria configuração e chave.

## Mapa do código

Para quem contribui. Um conceito por arquivo; o comentário de documentação do módulo, no topo de cada arquivo, diz o que ele cobre.

| Camada | Onde | Cobre |
|---|---|---|
| hostd (crew server e Mac) | `crates/atlas-host/src/crew/` | roteamento de comandos (`mod.rs`) para `handlers/` (crewmates, tarefas, configurações); `hub.rs` (o hub do crew); `store/` (tipos em disco, a migração do layout antigo, `archive.rs`: o arquivo de exportação e importação); `attachments.rs` (imagens em uma tarefa: limites, a verificação de tipo pelos bytes, nomes seguros, armazenamento, a cópia do agente, envio e busca em pedaços); `voice/` (ditado: `audio` o envio, o limite de 300 s e a exclusão, `engine` o whisper.cpp e o endpoint hospedado, `vocab` dicas e substituições; o lado do Telegram é `telegram/voice_notes.rs`); `journal/` (o diário de chamadas: `classify`, `feed`, `recovery`); `devenv/` (os serviços e o offset de portas de uma tarefa, a parada no fim dela, o gate pela fila pesada); `store/review.rs` e `runner/review.rs` (a revisão de uma tarefa terminada); `runner/` (uma tarefa: fila, `pty`, `conversation`, `prompt`, `action`, `outcome`, `summary`, `recover` para tarefas que um reinício interrompeu, `uncertain` para as chamadas que ele deixou abertas, `guard`/`gate`/`tape` para as proteções contra o agente); `events.rs` (todo evento push, um builder para cada); `pane.rs` (a chave de painel `crew:`); `engine/` (omp, claude, codex, opencode); `triggers/` e `schedule.rs` (automações); `github/` (login e API do `gh`; `github/app/`: o GitHub App, veja [GitHub App](#github-app)); `telegram.rs`; `push.rs`; `project.rs` (checkout); `mcp.rs` (`atlas-crew-mcp`); `locate/` (a ferramenta `locate`: `route.rs` caminho da URL para arquivos de rota por framework, `rank.rs` as caixas de elementos da página e seu ranking, `mod.rs` a requisição, a captura com `dom: true` e o mapeamento para o código-fonte); `capture/` (a ferramenta `capture`: `spec.rs` regras de requisição e de relatório, `detectors.mjs` + `detectors.rs` + `fixtures/` os detectores de UI temporários, `runner.mjs` o script embutido do Playwright, `package-lock.json` o lock do qual o `npm ci` instala); `uigate/` (a ferramenta `ui_gate`: plano por mudança, nova execução do que falhou, regressões); `relay/` (do celular para o crew server); `tests/` (testes de integração por área, helpers compartilhados em `tests/fixture.rs`) |
| rotas de hook | `crates/atlas-host/src/agents/hook_server.rs` | `/crew/<id>/ask`, `/crew/<id>/set_profile`, `/crew/<id>/capture`, `/crew/<id>/locate`, `/crew/<id>/ui_gate`, `/crew/<id>/set_ui`, `/crew/<id>/dev`, `/crew/<id>/gate`, `/crew/<id>/hook/<token>` |
| CLI | `crates/atlas-cli/src/commands/crew/` | `atlas crew install\|update\|uninstall\|export\|import\|status\|logs\|login\|pause\|resume\|pair\|browsers\|voice`; o texto da unit, o plano de migração, o asset da release por arquitetura, os scripts de atualização e rollback e a decisão de saúde (`binary.rs`), os scripts e decisões de exportação, importação e desinstalação (`transfer.rs`), os scripts de instalação e status dos browsers do capture (`browsers.rs`) e o leitor do relatório de dependências do Playwright que monta o único `apt-get` de root (`apt.rs`) são funções puras com testes |
| Backend do Desktop | `crates/atlas-desktop/src/crew.rs` | o registro de servidores (`crew-servers.json`), os comandos Tauri `crew_servers_*` (`crew_servers_set_admin` guarda o endereço de administrador), `crew_server_install`, `crew_browsers_status`, `crew_browsers_install`, `crew_agent_*` |
| Interface do Desktop | `apps/desktop/src/lib/crew/` e `apps/desktop/src/lib/stores/crew.svelte.ts` | workspace, quadro, editor, configurações, onboarding, automações, o catálogo de aparências |
| Mobile | `apps/mobile/lib/features/crew/` | aba do crew, chat, perfil, automações, transporte do relay |
| Relay de push | `services/push-relay/` | o relay opcional |

**Regra de nomes no protocolo.** Uma operação em um crewmate é `crewmate_<verb>` (`crewmate_create`, `crewmate_task`, `crewmate_triggers_set`); uma operação no nível do crew é `crew_<verb>` (`crew_settings_get`, `crew_github_login_start` e, no relay do celular, `crew_servers`, `crew_call`, `crew_event`). Os eventos push seguem a mesma regra (`crewmate_updated`). Os campos JSON usam `crewmate_id`, e as listas usam `"crewmates"`. Os comandos Tauri do desktop são `crew_servers_*`, `crew_server_install`, `crew_browsers_*`, `crew_agent_*`. As chaves de painel PTY são `crew:<crewmate id>:<task id>`.

**No disco** (`<hostd dir>` é `~/.atlas` em um Mac, `<crew home>/.atlas` em um crew server):

```text
<hostd dir>/crew.json                  crew-level settings
<hostd dir>/groups/<group id>.json      a crew group (0600): id, name, projects, created_at
<hostd dir>/groups/<group id>/          what a group owns beyond a few keys: instructions.md, secrets.json (0600), defaults.json, status.json
<hostd dir>/groups/<group id>/teams/<team id>.json   a team of the group (0600): id, name, mission, created_at
<hostd dir>/crew/policy/teams/<team id>.json   a team's policy (rules, budget)
<hostd dir>/crew-audit.jsonl            crew-wide audit (crewmates created/deleted, groups created/updated/deleted, pause/resume)
<hostd dir>/capture/                      package.json, package-lock.json, runner.mjs, detectors.mjs, node_modules/playwright, browsers/ (atlas crew browsers install)
<hostd dir>/crew/<crewmate id>/
    crewmate.json                      definition (0600)
    group.json                         the crewmate's group (`{"group": "<id>"}`); absent in the default group
    org.json                           its team, reports_to and charter (`{team?, reports_to?, charter?}`); absent: none
    tasks.jsonl                        task log: a full record per state change (last one per id wins) plus one `{"step_of", "step"}` line per live step; compacted to one record per task once it has doubled past 4 MiB
    tasks.idx                          the task log's index (order and latest state per task, plus a fingerprint of the log), so a restart parses only what was appended since; a missing or mismatching one is rebuilt from the log
    attachments/<task id>/<name>       a task's images (0600): sent with it, or screenshots the agent took (`capture`)
    uploads/<upload id>/               pieces of an image on its way to a task (removed when the task takes it, or after 1 hour without a piece)
    memory.md                          memory, 64 KiB max
    session.json                       agent session to resume
    secrets.json                       secrets (0600)
    usage.jsonl                        per-task usage records; past 1 MiB it is rotated into usage-<YYYY-MM-DD>.jsonl.gz (the day of its newest record), 400 rotated files kept; usage totals sum all of them
    audit.jsonl (+ .1 … .4, .<n>.gz)   append-only audit, rotated at 1 MiB; the oldest rotated file is archived as audit.jsonl.<first seq>.gz
    approvals.jsonl                    the record of each held approval (asked, decided, expired), see Approval records
    ui-gate/<task id>/                 the UI gate's shots and ui-gate.json
    devenv/<task id>.json              o ambiente de desenvolvimento de uma tarefa em execução (o offset de portas, se iniciou serviços), removido quando a tarefa termina; um resto é parado no próximo início
    dom/<task id>/                     element boxes of `capture {dom: true}` (JSON, one per combination)

    work/                              git worktree of the project
    <trigger id>_seen.jsonl            GitHub events already handled (newest ids kept, 256 KiB max)
<hostd dir>/projects/<slug>/           shared clone per Git project
~/.atlas/desktop/crew-servers.json     Atlas Desktop's list of crew servers ([{host, name, admin?: {target, port?}}])
```

Os logs `*.jsonl` resistem a falhas: os leitores vão linha por linha e decodificam com perda, então uma linha cortada ou um byte que não é UTF-8 custa só aquele registro e nunca os seguintes; quem escreve primeiro encerra uma última linha cortada, para que o próximo registro não fique colado nela; o `tasks.jsonl` é lido por um índice em memória (o arquivo é analisado uma vez por processo, depois só o que foi acrescentado), então listar crewmates e a verificação de cancelamento de 30 s não leem nada do disco; os arquivos gravados de forma atômica (`crewmate.json`, `crew.json`, `secrets.json`, um log compactado) são sincronizados com o disco, junto com a pasta deles, antes da renomeação. Uma linha que uma versão não consegue ler é mantida pela compactação, não descartada.

Testes que fixam o contrato: testes em Rust gravam as fixtures JSON a partir dos serializadores reais (`UPDATE_FIXTURES=1 cargo test -p atlas-host`) em uma só pasta, `testdata/crew/` (`crewmate_list.json`, `crewmate_tasks.json`, `crewmate_task_summarized.json`, `crewmate_task_resumed.json`, `crewmate_task_review.json`, `crewmate_task_event.json`, `crewmate_task_attachments.json`, `crewmate_task_prove_ui.json`, `task_actions.json`, `crew_engine_status.json`, `crew_engine_login.json`, `crew_telegram_status.json`, `crew_voice.json` e as demais); Rust, o desktop e o celular leem os mesmos arquivos de lá, então um campo renomeado em um lado falha no outro. Nunca edite uma fixture à mão.

## Referência

### Ambiente

| Variável | Onde | Efeito |
|---|---|---|
| `ATLAS_CREW_HOST=1` | a unit | liga o subsistema do crew; sem ela, todo comando `crewmate_*` e `crew_*` dá erro |
| `ATLAS_HOSTD_IDLE_SECS=never` | a unit | desativa a saída do hostd por inatividade, para o serviço continuar no ar |
| `ATLAS_PUSH_RELAY` | a unit | `off` desativa o push; uma URL seleciona um relay próprio (o build do app precisa usar o mesmo) |
| `ATLAS_CREW_BINARY` | sua máquina | o mesmo que `atlas crew install --binary` |
| `ATLAS_CREWMATE_ID` | dentro de uma tarefa | o crewmate que a executa (lido por `atlas-crew-mcp`) |

### A unit do systemd

```ini
[Unit]
Description=Atlas Crew (atlas hostd)
After=network-online.target
Wants=network-online.target
[Service]
User=atlas-crew
Environment=ATLAS_HOSTD_IDLE_SECS=never
Environment=ATLAS_CREW_HOST=1
Environment=PATH=<home>/.atlas/bin:<home>/.bun/bin:<home>/.local/bin:<home>/.opencode/bin:<home>/.npm-global/bin:/usr/local/bin:/usr/bin:/bin
ExecStart=/usr/local/lib/atlas-crew/atlas hostd
Restart=always
RestartSec=5
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=read-only
ReadWritePaths=<home> -/var/lib/atlas-cm
PrivateTmp=true
ProtectKernelTunables=true
ProtectControlGroups=true
RestrictSUIDSGID=true
MemoryMax=80%
TasksMax=4096
[Install]
WantedBy=multi-user.target
```

`User=` é `atlas-bot` e `<home>` é `/var/lib/atlas-bot` em um servidor que já tinha esse usuário.

O que o hardening faz e o que ele custa (toda diretiva existe no systemd 245, Ubuntu 20.04, o servidor mais antigo que o instalador aceita):

| Diretiva | Efeito |
|---|---|
| `ProtectSystem=strict` | todo o sistema de arquivos fica somente leitura, exceto `ReadWritePaths` e `/dev`, `/proc`, `/sys` |
| `ProtectHome=read-only` | `/home`, `/root` e `/run/user` ficam somente leitura: um crewmate não consegue alterar ali os arquivos de outros usuários |
| `ReadWritePaths=<home> -/var/lib/atlas-cm` | a home do crew continua gravável, onde quer que esteja, e a pasta pai dos crewmates também, quando o [isolamento](#um-usuário-linux-por-crewmate) criou uma (`-`: sem erro quando ela não existe). Tudo que os agentes instalam fica dentro dela e está no `PATH` (`~/.atlas`, `~/.bun`, `~/.local`, `~/.opencode`, `~/.npm-global`), então os agentes continuam funcionando |
| `ProtectKernelTunables=true`, `ProtectControlGroups=true` | `/proc/sys`, `/sys` e a árvore de cgroups ficam somente leitura |
| `RestrictSUIDSGID=true` | o serviço não consegue criar arquivos setuid nem setgid |
| `MemoryMax=80%` | o kernel mata o serviço (o hostd e todos os agentes sob ele) quando passa de 80% da memória do servidor, em vez de derrubar o host. Exige cgroup v2 (o padrão desde o Ubuntu 21.10 e o Debian 11); no cgroup v1 o limite é ignorado |
| `TasksMax=4096` | no máximo 4096 processos e threads, o que barra uma fork bomb. Um build muito paralelo pode chegar a esse limite: aumente-o com um drop-in (`systemctl edit atlas-crew`) |

Para mudar um limite sem reinstalar, use um drop-in; o `atlas crew install` reescreve o arquivo da unit, mas não o `/etc/systemd/system/atlas-crew.service.d/`.

### Comandos do protocolo

O mesmo socket NDJSON de todo comando do hostd (`~/.atlas/hostd.sock`, ou o do crew server). Os clientes verificam antes se `info.caps` tem `"crew"`.

| Comando | Argumentos | Resposta |
|---|---|---|
| `crewmate_list` | `{}` | `{crewmates:[…], paused}` |
| `crewmate_pause`, `crewmate_resume`, `crewmate_archive` | `{id}` | `{id, status}` (`active`, `paused`, `archived`); veja [Pausar e retomar](#pausar-e-retomar). Emite o push `crewmate_updated`; capacidade `crewmate_status`, escopo `act` do Mobile; o processo do próprio crewmate é recusado |
| `crew_pause`, `crew_resume` | `{}` | `{}`; veja [Pausar e retomar](#pausar-e-retomar). Emite o push `{"ev":"crew_paused","paused":bool}` (escopo `read` do Mobile: não leva entrada de ferramenta) |
| `crewmate_create` | `{name, role, agent, approval?, mode?, workdir?, look?, engine?, project?}` | o crewmate; sem `mode` (nem o legado `approval`) começa no `default_approval` do crew (`bypass` para um engine que não consegue perguntar) |
| `crewmate_update` | `{id, name?, role?, agent?, approval?, look?, spoken_replies?, …}` | o crewmate; `spoken_replies` pede ao agente dele uma linha `spoken:` ([Respostas faladas](#respostas-faladas)) |
| `crewmate_set_approval` | `{id, mode}` (`ask`, `edits`, `bypass`) | o crewmate; só clientes do dono (escopo `approve` no Mobile); recusas codificadas `crew.approval.bypass_disabled`, `crew.approval.unsupported_engine`, `crew.approval.forbidden`; veja [Modos de permissão](#modos-de-permissão) |
| `group_list` | `{}` | `{groups:[{id, name, projects, created_at, members:[id do crewmate], status}]}`, do mais antigo; `status` é `active` ou `paused` (capacidade `group_status`); capacidade `crew_groups`; escopo `read` no Mobile |
| `group_create`, `group_update`, `group_delete` | `{name, projects?}`, `{id, name?, projects?}`, `{id}` | o grupo, o grupo, `{}`; codificados `crew.group.name_taken`, `crew.group.not_found`, `crew.group.not_empty`, `crew.group.forbidden`; `crewmate_update`, `crewmate_triggers_set` e `crewmate_set_group` acrescentam `crew.group.project_outside`; escopo `act` no Mobile; push `{"ev":"group_changed","group_id"}` (escopo `read`) |
| `group_pause`, `group_resume` | `{id}` | o grupo, com o `status`; veja [Pausar e retomar](#pausar-e-retomar). Recusas com código `crew.group.not_found`, `crew.group.forbidden`; push `group_changed`; capacidade `group_status`, escopo `act` do Mobile |
| `crewmate_set_group` | `{id, group?}` | o crewmate; `group` ausente ou `null` é o grupo padrão; escopo `act` no Mobile |
| `agent_approve` | `{pane, req, allow, scope?, comment?, action_hash?}` | `{}`; `scope` é `once` (padrão) ou `task`; `comment` chega ao agente; um hash que não é o da chamada que espera é recusado com `crew.approval.stale` |
| `agent_approve_voice` | `{pane, req, transcript, lang?}` | `{verdict, comment?, reason?}`; escopo Mobile `approve`. Veja [Respostas por voz aos cards](#respostas-por-voz-aos-cards) |
| `crewmate_action_answer_voice` | `{id, task, transcript, lang?}` | `{verdict, choice?, reason?}`; escopo Mobile `act` |
| `crewmate_delete` | `{id}` | `{}`; cancela as tarefas em execução e na fila e espera o turno em execução terminar, remove a worktree do Git e as branches `atlas/<id>/…` do clone compartilhado, e depois a pasta do crewmate. Um turno que ainda grave depois disso é recusado, então a pasta não é recriada |
| `crewmate_task` | `{id, prompt, source, tz?, attachments?, ui?, dictated?}` | `{task}`; `ui: true` a torna uma [tarefa de UI](#tarefas-de-ui-e-prova); `dictated: true` avisa o agente de que o prompt foi ditado ([Ditado](#ditado)); `attachments` são até 4 imagens, `[{name, data_b64}]` ou `[{name, upload}]`, veja [Imagens nas tarefas](#imagens-nas-tarefas) |
| `crewmate_attachment_put` | `{id, upload, seq, data_b64, last?}` | `{staged, last}`; um pedaço (no máximo 512 KiB brutos) de uma imagem grande demais para uma linha do protocolo, com os pedaços em ordem a partir de `seq` 0. Escopo `act` do Mobile |
| `crewmate_attachment` | `{id, task, name, offset?, limit?}` | `{name, mime, bytes_len, offset, data_b64, last}`; um pedaço (no máximo 512 KiB brutos) de uma imagem armazenada, sendo `name` um dos `attachments` da tarefa. Escopo `read` do Mobile |
| `crewmate_tasks` | `{id, limit?}` | `{tasks:[…]}` da mais nova para a mais antiga, padrão 50 |
| `crewmate_cancel` | `{id, task}` | `{}` |
| `crewmate_budget_raise` | `{id, command_id?}` | `{raised: [{limit, from, to}]}`; "aumentar por hoje" sem card, veja [Orçamentos](#orçamentos). Cap `crew_budget`, escopo `act` no Mobile |
| `crew_value` | `{since, until?, scope?, id?, lookup?}` | o relatório de valor de uma janela; veja [Resumos e o relatório de valor](#resumos-e-o-relatório-de-valor). Cap `crew_value`, escopo Mobile `read` |
| `crew_digest_get`, `crew_digest_set`, `crew_digest_list` | `{}`, `{digests?, lookup?}`, `{limit?, before?}` | a configuração dos resumos, a mesma depois de uma mudança (só do dono, nunca de um celular), os resumos feitos. Cap `crew_value`, escopo Mobile `read` para `get` e `list` |
| `crew_attention` | `{}` | `{entries:[{id, kind, crewmate_id, crewmate_name, task_id, since, age_s, answer, …}]}`, da mais antiga para a mais nova; veja [Eventos da execução e o que precisa de você](#eventos-da-execucao-e-o-que-precisa-de-voce). Cap `crew_run_events`, escopo Mobile `read` |
| `crew_run_since` | `{id, task, seq?, limit?}` | `{events, last_seq, more, truncated}`: os eventos `crew_run` depois de `seq`, no máximo 500. Cap `crew_run_events`, escopo Mobile `read` |
| `push_wants` | `{caps}` | `{caps}`: os pushes que esta conexão quer além do que todo cliente recebe (`crew_run_events`); todo hostd. Escopo Mobile `read` |
| `crewmate_answer` | `{id, ask_id, key?, text?}` | responde a uma pergunta de `ask_user` |
| `crewmate_action_answer` | `{id, task, value, attachments?}` | responde a uma ação em espera: um segredo, um texto, uma escolha, `add`/`skip`, `override`/`retry` para uma recusa, `happened`/`not_happened` para um card `uncertain_call`; `attachments` (até 4 imagens, como as de uma tarefa) só com `retry` em um card `refused` ou `prove_ui` |
| `crewmate_memory`, `crewmate_memory_set` | `{id}`, `{id, text}` | `{text}`, `{}` (64 KiB no máximo) |
| `knowledge_list` | `{scope?, status?, limit?}` | `{records, counts:{pending, active, retracted}, policy:{write, ttl_days, error?}, scopes:[{scope, kind, label}]}`; pendentes primeiro, depois os mais novos; cap `crew_knowledge`; escopo do celular `read`; veja [Memória da organização](#memória-da-organização) |
| `knowledge_add`, `knowledge_update`, `knowledge_decide`, `knowledge_policy_set` | `{scope, text, confidence?, expires?}`, `{id, text?, confidence?, expires?}`, `{id, action}` (`approve`, `retract`, `restore`, `delete`), `{write?, ttl_days?}` | o registro, o registro, o registro (`{}` para `delete`), a política; falhas com código `crew.knowledge.not_found`, `crew.knowledge.full`, `crew.knowledge.forbidden`; push `{"ev":"knowledge_changed","scope"?,"id"?}` (escopo do celular `read`); escopo do celular `act` |
| `crewmate_routine_set` | `{id, routines}` | `{}`; legado: cada rotina é adicionada como automação de agendamento, ou atualiza a que tem o id dela; um cron inválido é rejeitado |
| `crewmate_triggers_set` | `{id, triggers[]}` | `{}`; veja [Automações](#automações) |
| `crewmate_secret_set` | `{id, key, value}` | `{}` |
| `crewmate_usage` | `{id?, since?}` | registros de uso |
| `crewmate_audit` | `{id, since?, limit?, kind?}` | `{entries:[…]}` da mais nova para a mais antiga, padrão 200; `since` em segundos unix. Escopo `read` do Mobile |
| `crew_audit` | `{since?, limit?, kind?}` | o log de todo o crew, no mesmo formato |
| `crew_telegram_status`, `crew_telegram_set`, `crew_telegram_link` | `{}`, `{token?}`, `{}` | `{configured, chats}`, `{}`, `{code}` (só no desktop; o token nunca é devolvido) |
| `crew_toolchain_status` | `{}` | `{isolated, rustup_home, proxies, toolchains:[{name, components}], projects:[{file, channel, components, targets, missing:{toolchain, components, targets}, met, fix}]}`; `isolated: false` em um servidor sem usuários por crewmate; escopo Mobile `read` |
| `crew_toolchain_record` | `{channel, components?, targets?}` | `{}`; audita `toolchain_synced`, só o dono (o que `atlas crew toolchain sync` chama por `atlas hostd --crew-toolchain-record`); recusado no celular |
| `crew_voice_status` | `{}` | `{enabled, engine:{kind, label, model, ready, detail}\|null, max_seconds, audio, languages, replacements}`; escopo `read` no Mobile |
| `crew_voice_set` | `{enabled?, engine?, replacements?}` | o mesmo de `crew_voice_status`; só o dono (`crew.voice.forbidden`), recusado para celulares. Veja [Ditado](#ditado) |
| `crewmate_voice_put` | `{upload, piece_b64, last?}` | `{upload, bytes}`; `upload: ""` abre um (o id é do hostd), partes de até 512 KiB de um WAV PCM mono de 16 kHz; recusado para celulares. Falhas `crew.voice.too_long`, `crew.voice.bad_audio` |
| `crewmate_transcribe` | `{id, upload, language?, partial?}` | `{text, raw, engine:{kind, label}, language, duration_ms, partial}`; falhas `crew.voice.off`, `crew.voice.not_installed`, `crew.voice.engine_failed` |
| `crew_settings_get`, `crew_settings_set` | `{short_replies, short_replies_model?}` | configurações do crew |
| `crew_engine_status`, `crew_engine_login` | `{refresh?}`, `{engine}` | `{engines:[{engine, state, reason?}]}` com `state` `signed_in` / `needs_signin` / `not_installed` / `unknown`; `{engine, pty}` (um terminal que roda só o login daquele engine; `unknown engine` para qualquer nome fora da lista de permitidos). Escopo `read` / `act` do Mobile; o login nunca passa pelo relay. Push `{"ev":"crew_engine_auth","engine","state","crewmate"}` (escopo `read` do Mobile). Veja [Entrar pelo celular](#entrar-pelo-celular) |
| `crew_github_status`, `_login_start`, `_login_poll`, `_logout`, `_connect_resume` | `{}` | veja [GitHub](#github) |
| `push_register`, `push_unregister` | `{token, platform:"fcm", grant}`, `{token}` | `{}`; `grant` é o que o relay emitiu para o token (opcional no protocolo para apps mais antigos que a autenticação do relay, que então não recebem notificações) |
| `mobile_invite`, `mobile_invites`, `mobile_invite_dismiss` | `{url, name}`, `{}`, `{url}` | convites só do desktop para celulares (TTL de 120 s) |
| `crew_servers`, `crew_call`, `crew_event` | `{}`, `{server, cmd, args}`, push | relay do celular para o crew server |

### Objeto crewmate

```json
{
  "id": "a1b2c3d4",
  "name": "Reviewer",
  "role": "Review PRs and leave inline comments.",
  "agent": "claude",
  "approval": "ask",
  "mode": "ask",
  "state": "idle",
  "queued": 0,
  "running_task": { "id": "e5f6a7b8", "pane": "crew:a1b2c3d4:e5f6a7b8" },
  "last": { "text": "Done. Left 3 comments.", "state": "done", "ts": 1729612800 },
  "pending_approval": { "req": "r1", "tool_name": "Bash", "tool_input": {}, "pane_key": "crew:a1b2c3d4:e5f6a7b8" },
  "triggers": [
    {
      "id": "t1", "kind": { "type": "schedule", "cron": "0 9 * * 1-5" },
      "enabled": true, "prompt": "Review the open PRs and summarize.",
      "tz": "America/Sao_Paulo", "last_fired": 1729612800, "next_fire": 1729699200
    }
  ]
}
```

- `state`: `idle`, `working` (uma tarefa está rodando) ou `needs_you` (uma aprovação de ferramenta está pendente, ou uma tarefa está parada em um card).
- `running_task` existe só enquanto uma tarefa roda; `pane` é a chave para anexar um terminal.
- `last`: o resultado, o erro ou o prompt da tarefa mais recente (os primeiros 140 caracteres), o estado final e a hora.
- `pending_approval` existe só em `needs_you`; uma tarefa parada em qualquer card (`waiting_task`) também é `needs_you`, embora o runner dela continue ocupado, então `running_task` está presente ali e o Stop funciona. Um servidor anterior a isso (1.5.0-alpha.26 e antes) dizia `working`; o desktop corrige isso onde a resposta ainda mostra o card.
- `waiting_task` (ausente, a menos que uma tarefa esteja parada em um card): `{id, action, result, attachments}`, o card em que a tarefa está (a que o runner segura, ou a parada mais recente) e as imagens que o agente tirou para ela (só as do agente, como registros). O Captain's call do Atlas Mobile lista a partir dele um crewmate com um card `refused` ou `prove_ui`, com Retry e Override ali mesmo. A presença dele faz `state` ser `needs_you`, seja qual for o tipo de card.
- `spoken_replies` (bool, sempre presente): o agente é instruído a terminar as respostas com uma linha `spoken:`.
- `group` (string, só para membro de um grupo): o id do grupo do crew ([Grupos](#grupos)). Ausente no grupo padrão e em um servidor anterior aos grupos.
- `triggers` está sempre presente; `next_fire` é calculado pelo servidor.

### Objeto de tarefa

```json
{
  "id": "e5f6a7b8",
  "ts": 1729612800,
  "source": "mobile",
  "prompt": "Review the open PRs.",
  "state": "done",
  "pane": "crew:a1b2c3d4:e5f6a7b8",
  "result": "Left 3 comments on #42.",
  "error": null,
  "started_at": 1729612801,
  "finished_at": 1729612900,
  "steps": [{ "ts": 1729612820, "text": "Reading PR diff…" }]
}
```

- `source`: `mobile`, `desktop`, `telegram` ou `trigger` (`routine` em tarefas gravadas antes de as rotinas virarem automações).
- `error_code` (ausente se não definido): o nome estável de `error` quando o hostd encerrou a tarefa por conta própria: `crew.budget.wall_time` (o limite sob o qual rodou está em `run.budget.wall_minutes`) ou `crew.budget.stopped` ([Orçamentos](#orçamentos)); os clientes o redigem no seu idioma.
- `outcome` (ausente se não definido): `quiet`, uma tarefa `done` de uma automação com `quiet_ok` cujo agente não tinha nada a relatar; ninguém foi notificado ([Um portão na frente de cada início](#um-portão-na-frente-de-cada-início)).
- `state`: `queued`, `running`, `waiting_action`, `done`, `failed` ou `cancelled`.
- `steps` pode estar vazio; `started_at` e `finished_at` ficam ausentes até serem atingidos. Outros campos opcionais: `reply`, `reply_full`, `summarized`, `title`, `preparing`, `ask`, `action`, `answer`, `usage` (a soma dos turnos da tarefa), `waited_s` e `waiting_since` (segundos que a tarefa esperou por uma pessoa e desde quando espera; [Resumos e o relatório de valor](#resumos-e-o-relatório-de-valor)), `trigger_id`, `tz`, `resumed` (um reinício a interrompeu e ela começou de novo) e `restarts` (quantos).
- `attachments` (ausente sem imagens): as imagens enviadas com o prompt, `[{name, mime, bytes_len, sha256, path, source?}]`. `name` é um nome de arquivo seguro e único dentro da tarefa, `mime` vem dos bytes do próprio arquivo, `path` é onde o agente a encontra na pasta de trabalho dele (`.atlas/attachments/<task id>/<name>`). Os bytes nunca fazem parte de uma tarefa: busque-os com `crewmate_attachment`. Veja [Imagens nas tarefas](#imagens-nas-tarefas). `source` é `"agent"` para uma captura que o crewmate fez e fica ausente para o que você enviou.
- `spoken` (string, sempre presente, `""` até a tarefa terminar ou quando não há nada a ler): o que um cliente lê em voz alta ([Respostas faladas](#respostas-faladas)).
- `ui` (ausente, a menos que seja true): a tarefa é uma [tarefa de UI](#tarefas-de-ui-e-prova).
- `run` (ausente enquanto vazio): o registro da execução, veja [O que o registro de uma tarefa guarda](#o-que-o-registro-de-uma-tarefa-guarda).
