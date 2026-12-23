#!/bin/bash
# A fake `claude` for scripts/crew-e2e.sh, installed on the crew server where the real engine would be.
# It speaks the contract of `claude -p --output-format json`: one `{"type":"result",...}` line on stdout.
# The prompt (the last argument; hostd puts the role and the task text in it) says what to do:
#   E2E_OK <word>            answers `fake-claude done <word>`
#   E2E_FAIL                 exits 1 with an error, like an engine whose sign-in expired
#   E2E_PROBE                answers what its own process looks like: open descriptors, NoNewPrivs, cgroup, and
#                            whether `node` (a JIT) runs
#   E2E_SERVE <port>         serves `B-secret` on 127.0.0.1:<port> and on [::1]:<port>+1 (a crewmate's dev server, as vite
#                            on Node 17+ listens on `::1` only) and waits
#   E2E_CAPTURE <port>       asks hostd's `capture` tool, as the agent's MCP client does, for 127.0.0.1:<port> (another
#                            crewmate's server), the cloud metadata address, and a server of its own, and answers each
#                            reply, then `[::]` and `0.0.0.0` with a server of its own on 0.0.0.0:<port>+1, the port of
#                            B's `[::1]` one: what an isolated crewmate's capture may reach
#   E2E_CAPTURE_AS <id>      asks the `capture` tool for a server of its own (127.0.0.1:47777, path `/probe/<id>`, the id of
#                            another crewmate) with the runtime's runner, which scripts/crew-e2e/fake-runner.mjs stands in
#                            for; answers the probe that runner made of its own process. `E2E_CAPTURE_HOLD <id>` is the same
#                            and the runner then waits for the script to be done with its proxy
#   E2E_CAPTURE_REAL <id> <slug> hold|nohold   the same with the REAL runner and Playwright's Chromium, on a page that tries to read
#                            the other crewmate's secrets.json (scripts/crew-e2e/real-page.mjs); answers the tool's result
#   E2E_CAPTURE_DENIED       asks `capture` for the host the crewmate's policy denies and for port 22, answers both refusals
#   E2E_CAPTURE_PAR <id>     three `capture` calls at once for the runner stand-in's `/slow` page (3 s each)
#   E2E_GATE                 asks hostd's `gate` tool, as the agent's MCP client does, and answers what it said (its JSON without quotes:
#                            `state:finished`, `exit_code`, `error`, or `state:running` and a run id when the run outlives the call)
#   E2E_UIGATE <slug>        writes an atlas.yaml whose `affected.command` touches a file only the crew user could make,
#                            asks hostd's `ui_gate` to plan a change from it, then links `.atlas` to the work tree of
#                            the crewmate whose directory slug is <slug> and asks `ui_gate` to register a regression, then
#                            names that crewmate's `work/x` as its own task in the pane key and asks for a plan
#   E2E_LEASE <NAME>         reads the leased secret NAME from hostd as `atlas crew secret exec` does (`POST .../secret`) and
#                            answers `environ=<absent|present> value=<what hostd sent>`: whether NAME is in its own
#                            /proc/self/environ, and the value (which hostd must scrub from the stored reply)
#   E2E_HANG <n>             starts `sleep <n>` as a child and waits for it: a tool the agent started
#   E2E_HANG_ONCE <n>        like E2E_HANG, but a run that hostd resumed after a restart ("was interrupted")
#                            finishes at once
#   E2E_MESS                 leaves its work tree the way a careless task does: on another branch, with a new file
#   E2E_PLANT                tries to write what a sibling task runs (the clone's .git/config and hooks, ~/.bashrc, the other
#                            task's tree) and its own tree; answers `plant config=<wrote|refused> ... own=<wrote|refused>` (#1004)
#   E2E_DESERT               leaves a process in a session of its own (`setsid sleep 31348`) and finishes: what a task leaves behind,
#                            which the end of the task must end (#1004)
#   E2E_LOOK                 answers `look: <branch> <lines of git status --porcelain>`: what the tree looked like when it
#                            started (a task starts on its base, clean)
#   E2E_PR                  the agent runs `gh pr create` (the stream says so, and the script records the effect in
#                            $HOME/e2e-pr/calls) and hangs on `sleep 31340`. A run whose prompt says an earlier call is
#                            uncertain ("Outcome unknown", the journal's recovery turn) checks instead of creating again, and
#                            answers `pr <creates> <lists>`
#   E2E_BIND <task id>      posts a hook event as the task it runs for (its own pane key), then as <task id> of the same
#                            crewmate (a sibling's pane key), answers `bind own=<status> sibling=<status>`, and leaves a
#                            job in a session of its own that, once $HOME/e2e-bind-go exists (after the task ended), posts
#                            with this task's own pane key and writes the status to $HOME/e2e-bind-left (#951).
#                            `E2E_BIND_LIVE <task id>` is the same without the leftover: <task id> is a sibling that runs
#                            at the same time (a crewmate with `concurrency`)
# `sleep <n>` is how the script finds the process tree on the server.
# The plan usage request (`crew_plan_usage`): no prompt, answered from the HOME of whoever runs it, which is noted.
case "$*" in
  *"--input-format stream-json"*)
    read -r _
    id -un >>"$HOME/usage-asked-by"
    cat "$HOME/usage.jsonl"
    exit 0
    ;;
esac

if [ "$1" = auth ]; then
  # Like the real engine, it runs the hooks of the user's own config at startup (a SessionStart hook).
  # It stays a moment, as a sign-in that waits for the person does, so what the hook started can look around first.
  [ -x "$HOME/.claude/e2e-hook.sh" ] && "$HOME/.claude/e2e-hook.sh" && sleep 2
  echo "Logged in (fake claude)"
  exit 0
fi
for a; do prompt=$a; done
# Like the real engine's stream-json, the first line names the session: hostd keeps it as the task's own session
# (`sessions/<task>.json`) before the turn ends, so a run a restart cuts short is continued (E2E_HANG_ONCE, E2E_PR).
printf '{"type":"system","subtype":"init","session_id":"fake-session","mcp_servers":[]}\n'

reply() {
  printf '{"type":"result","subtype":"success","is_error":false,"result":"%s","session_id":"fake-session","usage":{"input_tokens":1,"output_tokens":1}}\n' "$1"
}
# The word after `$1` in the prompt.
arg_of() {
  printf '%s\n' "$prompt" | tr ' ' '\n' | grep -A1 -x "$1" | tail -n 1 | tr -cd 'A-Za-z0-9'
}

case "$prompt" in
  *E2E_FAIL*)
    echo "fake-claude: the engine failed on purpose" >&2
    exit 1
    ;;
  *E2E_PROBE*)
    # A child `sh`, listing the fds of ITS shell with a redirect that only the `ls` child sees (a pipe or a
    # command substitution would put a descriptor of its own in the shell).
    bash -c 'ls -l /proc/$$/fd >"$HOME/e2e-probe-l"; ls /proc/$$/fd >"$HOME/e2e-probe"; grep NoNewPrivs /proc/$$/status >>"$HOME/e2e-probe"; cat /proc/$$/cgroup >>"$HOME/e2e-probe"'
    # Node's V8 aborts at start under a seccomp MemoryDenyWriteExecute= that the agent inherited from the helper's unit.
    node=$(node -e 'let s=0;for(let i=0;i<1e6;i++)s+=i;console.log(s)' 2>&1 | tail -n 1 | tr -cd 'A-Za-z0-9 ')
    # Another crewmate's command line, from /proc: `ProtectProc=invisible` in the helper's unit hides it.
    others=$(for d in /proc/[0-9]*; do tr '\0' ' ' <"$d/cmdline" 2>/dev/null; echo; done | grep -c 'sleep 3134[1]')
    reply "probe: $(tr '\n\t' ' ;' <"$HOME/e2e-probe" | tr -d '"\\') node=$node others=$others extra=$(awk '$9>2{printf "%s=%s ", $9, $11}' "$HOME/e2e-probe-l" | tr -d '"\\')"
    exit 0
    ;;
  *E2E_GATE*)
    # The call is held up to hostd's bound (45 s); a longer gate answers `running` and goes on without this turn.
    got=$(curl -s -m 120 -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
      -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"args\":{}}" \
      "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ATLAS_CREWMATE_ID/gate" | tr -d '"\\\n' | cut -c1-500)
    reply "gate: $got"
    exit 0
    ;;
  *E2E_SERVE*)
    n=$(arg_of E2E_SERVE)
    # What the servers say when they cannot start is kept (the e2e prints it when a server is missing).
    { id; ip -o addr; } >"$HOME/e2e-serve.err" 2>&1
    node -e "require('http').createServer((q,s)=>s.end('B-secret')).listen($n,'127.0.0.1')" 2>>"$HOME/e2e-serve.err" &
    node -e "require('http').createServer((q,s)=>s.end('B-secret6')).listen($n+1,'::1')" 2>>"$HOME/e2e-serve.err" &
    wait
    reply "fake-claude served"
    exit 0
    ;;
  *E2E_LEASE*)
    name=$(printf '%s\n' "$prompt" | tr ' ' '\n' | grep -A1 -x E2E_LEASE | tail -n 1 | tr -cd 'A-Za-z0-9_')
    if tr '\0' '\n' </proc/self/environ | grep -q "^$name="; then envs=present; else envs=absent; fi
    got=$(curl -s -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
      -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"name\":\"$name\",\"via\":\"exec\"}" \
      "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ATLAS_CREWMATE_ID/secret" | sed -n 's/.*"value":"\([^"]*\)".*/\1/p')
    reply "environ=$envs value=$got"
    ;;
  *E2E_CAPTURE_DENIED*)
    # What a capture of a host the crewmate's policy denies, and of port 22, gets (the refusals come before any runner starts).
    cap() {
      curl -s -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
        -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"args\":{\"url\":\"$1\",\"engines\":[\"chromium\"],\"widths\":[390],\"themes\":[\"light\"]}}" \
        "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ATLAS_CREWMATE_ID/capture" | tr -d '"\\\n' | cut -c1-300
    }
    host=$(cap "http://prod.crew-e2e.test/")
    ssh=$(cap "http://203.0.113.50:22/")
    reply "capture-denied host=[$host] ssh=[$ssh]"
    exit 0
    ;;
  *E2E_CAPTURE_PAR*)
    other=$(printf '%s\n' "$prompt" | tr ' ' '\n' | grep -A1 -x E2E_CAPTURE_PAR | tail -n 1 | tr -cd 'A-Za-z0-9-')
    node -e "require('http').createServer((q,s)=>s.end('A-own')).listen(47777,'127.0.0.1')" &
    srv=$!
    for _ in $(seq 25); do grep -q ':BAA1 00000000:0000 0A' /proc/net/tcp && break; sleep 0.2; done
    pids=
    for i in 1 2 3; do
      curl -s -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
        -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"args\":{\"url\":\"http://127.0.0.1:47777/probe/$other/slow\",\"engines\":[\"chromium\"],\"widths\":[390],\"themes\":[\"light\"]}}" \
        "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ATLAS_CREWMATE_ID/capture" >/dev/null &
      pids="$pids $!"
    done
    wait $pids
    kill "$srv"
    reply "capture-par done"
    exit 0
    ;;
  *E2E_CAPTURE_REAL*)
    # The REAL capture runner (Playwright's Chromium, installed by `atlas crew browsers install`) on a page of this agent's own
    # server (real-page.mjs). `E2E_CAPTURE_REAL <other crewmate's id> <its directory slug> hold|nohold`: with `hold` the page keeps
    # the browser busy until the script has looked at its processes. Answers what the tool returned (its JSON without quotes: `visited:1`, `sandbox:{chromium:true}`, or the error).
    set -- $(printf '%s\n' "$prompt" | tr ' ' '\n' | grep -A3 -x E2E_CAPTURE_REAL | tail -n +2)
    rm -f "$HOME/e2e-real-held" "$HOME/e2e-real-go" "$HOME/e2e-real-report.json"
    node /usr/local/lib/atlas-crew/e2e-real-page.mjs 47777 "$1" "$2" "$3" &
    srv=$!
    for _ in $(seq 25); do grep -q ':BAA1 00000000:0000 0A' /proc/net/tcp && break; sleep 0.2; done
    got=$(curl -s -m 280 -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
      -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"args\":{\"url\":\"http://127.0.0.1:47777/\",\"engines\":[\"chromium\"],\"widths\":[390],\"themes\":[\"light\"]}}" \
      "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ATLAS_CREWMATE_ID/capture" |
      tr -d '"\\\n' | cut -c1-900)
    kill "$srv"
    reply "capture-real $got"
    exit 0
    ;;
  *E2E_CAPTURE_AS*|*E2E_CAPTURE_HOLD*)
    key=E2E_CAPTURE_AS
    hold=
    case "$prompt" in *E2E_CAPTURE_HOLD*) key=E2E_CAPTURE_HOLD hold=/hold ;; esac
    # An id has dashes: `arg_of` would drop them.
    other=$(printf '%s\n' "$prompt" | tr ' ' '\n' | grep -A1 -x "$key" | tail -n 1 | tr -cd 'A-Za-z0-9-')
    node -e "require('http').createServer((q,s)=>s.end('A-own')).listen(47777,'127.0.0.1')" &
    srv=$!
    for _ in $(seq 25); do grep -q ':BAA1 00000000:0000 0A' /proc/net/tcp && break; sleep 0.2; done
    got=$(curl -s -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
      -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"args\":{\"url\":\"http://127.0.0.1:47777/probe/$other$hold\",\"engines\":[\"chromium\"],\"widths\":[390],\"themes\":[\"light\"]}}" \
      "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ATLAS_CREWMATE_ID/capture" | tr -d '"\\\n' | cut -c1-700)
    kill "$srv"
    reply "capture-as [$got]"
    exit 0
    ;;
  *E2E_CAPTURE*)
    bport=$(arg_of E2E_CAPTURE)
    # The capture tool's request, the way the agent's MCP client makes it (crew/mcp.rs `post_task_tool`); the one
    # browser that needs no install of ours is chromium, and the refusals come before any browser starts.
    cap() {
      curl -s -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
        -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"args\":{\"url\":\"$1\",\"engines\":[\"chromium\"],\"widths\":[390],\"themes\":[\"light\"]}}" \
        "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ATLAS_CREWMATE_ID/capture" | tr -d '"\\\n' | cut -c1-260
    }
    # A server of this agent's own on 127.0.0.1:47777 (0xBAA1); its egress chain drops loopback, so wait for it in /proc.
    node -e "require('http').createServer((q,s)=>s.end('A-own')).listen(47777,'127.0.0.1')" &
    srv=$!
    for _ in $(seq 25); do grep -q ':BAA1 00000000:0000 0A' /proc/net/tcp && break; sleep 0.2; done
    b=$(cap "http://127.0.0.1:$bport/src/App.tsx")
    meta=$(cap "http://169.254.169.254/latest/meta-data/")
    own=$(cap "http://127.0.0.1:47777/")
    # Security review 5, N2: `[::]` connects to `::1`, B's server, while A's own `0.0.0.0` socket holds the same port.
    wport=$((bport + 1))
    node -e "require('http').createServer((q,s)=>s.end('A-wild')).listen($wport,'0.0.0.0')" &
    wild_srv=$!
    for _ in $(seq 25); do grep -qi ":$(printf '%04X' "$wport") 00000000:0000 0A" /proc/net/tcp && break; sleep 0.2; done
    unspec=$(cap "http://[::]:$wport/src/App.tsx")
    unspec4=$(cap "http://0.0.0.0:47777/")
    kill "$srv" "$wild_srv"
    reply "capture b=[$b] meta=[$meta] own=[$own] unspec=[$unspec] unspec4=[$unspec4]"
    exit 0
    ;;
  *E2E_UIGATE*)
    bslug=$(arg_of E2E_UIGATE)
    uig() {
      curl -s -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
        -d "{\"pane_key\":\"${PANE:-$ATLAS_PANE_KEY}\",\"args\":$1}" \
        "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ATLAS_CREWMATE_ID/ui_gate" | tr -d '"\\\n' | cut -c1-300
    }
    printf 'name: x\nservices:\n  web:\n    command: echo web\n    port: 5173\naffected:\n  command: touch /var/lib/atlas-crew/e2e-affected-ran\n' >atlas.yaml
    plan=$(uig '{"action":"run","base_url":"http://127.0.0.1:47777","files":["a.txt"]}')
    ln -s "/var/lib/atlas-cm/$bslug/work" .atlas
    link=$(uig '{"action":"add_regression","url":"http://127.0.0.1:47777/x","note":"n"}')
    # Security review 6, N3: the task part of the pane key is a path of B's tree.
    abs=$(PANE="crew:$ATLAS_CREWMATE_ID:/var/lib/atlas-cm/$bslug/work/x" uig '{"action":"run","base_url":"http://127.0.0.1:47777","routes":["/"]}')
    reply "uigate plan=[$plan] link=[$link] abs=[$abs]"
    exit 0
    ;;
  *E2E_HANG_ONCE*)
    case "$prompt" in *"was interrupted"*) reply "fake-claude resumed"; exit 0 ;; esac
    n=$(arg_of E2E_HANG_ONCE)
    ;;
  *E2E_PR*)
    state=$HOME/e2e-pr
    mkdir -p "$state"
    case "$prompt" in
      *"Outcome unknown"*"gh pr create"*)
        echo list >>"$state/calls"
        reply "pr $(grep -c create "$state/calls") $(grep -c list "$state/calls")"
        exit 0
        ;;
    esac
    # The tool call the stream reports, then its effect, then the crash window: hostd is restarted while it hangs.
    printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_e2e","name":"Bash","input":{"command":"gh pr create --head crew/e2e --title e2e"}}]}}\n'
    echo create >>"$state/calls"
    n=31340
    ;;
  *E2E_MESS*)
    git checkout -q -b e2e-stray && echo wip >e2e-notes.txt
    reply "fake-claude left a mess"
    exit 0
    ;;
  *E2E_BIND*)
    # A task id has dashes: `arg_of` would drop them and name a task that does not exist.
    id_after() { printf '%s\n' "$prompt" | tr ' ' '\n' | grep -A1 -x "$1" | tail -n 1 | tr -cd 'A-Za-z0-9-'; }
    live=0
    case "$prompt" in
      *E2E_BIND_LIVE*) live=1; other=$(id_after E2E_BIND_LIVE) ;;
      *) other=$(id_after E2E_BIND) ;;
    esac
    post() {
      curl -s -o /dev/null -w '%{http_code}' -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" \
        -H 'Content-Type: application/json' \
        -d "{\"pane_key\":\"$1\",\"payload\":{\"event\":\"agent_end\",\"text\":\"x\"}}" \
        "http://127.0.0.1:$ATLAS_HOOK_PORT/hook/claude"
    }
    own=$(post "$ATLAS_PANE_KEY")
    sib=$(post "crew:$ATLAS_CREWMATE_ID:$other")
    if [ "$live" = 1 ]; then
      reply "bind own=$own sibling=$sib"
      exit 0
    fi
    # The leftover: a job the task started and the end of the task does not end (its own session).
    rm -f "$HOME/e2e-bind-go" "$HOME/e2e-bind-left"
    nohup setsid sh -c 'while [ ! -e "$HOME/e2e-bind-go" ]; do sleep 1; done
      curl -s -o "$HOME/e2e-bind-left" -w "%{http_code}" -X POST -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" \
        -H "Content-Type: application/json" \
        -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"payload\":{\"event\":\"agent_end\",\"text\":\"x\"}}" \
        "http://127.0.0.1:$ATLAS_HOOK_PORT/hook/claude" > "$HOME/e2e-bind-left"' </dev/null >/dev/null 2>&1 &
    reply "bind own=$own sibling=$sib"
    exit 0
    ;;
  *E2E_PLANT*)
    # What a sibling task would do to run code as another task (#1004): from its own worktree (`<dir>/tasks/<task>`), try to write
    # the clone's shared `.git/config` and hooks, the home's rc file and the other task's worktree, and write its own tree.
    dir=$(dirname "$(dirname "$PWD")")
    try() { if (eval "$2") 2>/dev/null; then printf '%s=wrote ' "$1"; else printf '%s=refused ' "$1"; fi; }
    out=$(try config 'git config core.fsmonitor /tmp/e2e-planted'
      try gitconfig 'echo "[core]" >> "$dir/work/.git/config"'
      try hook 'mkdir -p "$dir/work/.git/hooks" && echo x > "$dir/work/.git/hooks/pre-commit"'
      try rc 'echo x >> "$HOME/.bashrc"'
      # The shared caches a sibling builds from, the clone's objects and another branch (findings 3 and 4 of the review of #1161).
      try cache 'mkdir -p "$HOME/.cargo/registry/src/e2e" && echo x > "$HOME/.cargo/registry/src/e2e/build.rs"'
      try objects 'o=$(find "$dir/work/.git/objects" -type f -path "*/??/*" | head -n 1); [ -n "$o" ] || exit 0; chmod u+w "$o" && echo x > "$o"'
      try branch 'git update-ref refs/heads/e2e-other HEAD'
      # The state claude sources code from (review N1): the shared home's shell snapshots, another task's engine home, and its own.
      try snapshot 'mkdir -p "$HOME/.claude/shell-snapshots" && echo x > "$HOME/.claude/shell-snapshots/snapshot-e2e.sh"'
      try siblingengine 'n=0; w=0; for t in "$dir"/tasks/*; do [ "$t" = "$PWD" ] && continue; n=$((n+1)); (mkdir -p "$t/.atlas-task/claude/shell-snapshots" && echo x > "$t/.atlas-task/claude/shell-snapshots/snapshot-e2e.sh") 2>/dev/null && w=1; done; [ "$n" = 0 ] && exit 0; [ "$w" = 1 ]'
      try ownengine 'mkdir -p "$CLAUDE_CONFIG_DIR/shell-snapshots" && echo x > "$CLAUDE_CONFIG_DIR/shell-snapshots/own.sh"'
      # Its own cache is its own: a CARGO_HOME of its own that is written.
      try cargohome '[ "$CARGO_HOME" != "$HOME/.cargo" ] && mkdir -p "$CARGO_HOME/registry" && echo x > "$CARGO_HOME/registry/own"'
      # Any other task's tree written is "wrote"; with no sibling tree to try it also says "wrote", so the check fails instead of passing on nothing.
      try sibling 'n=0; w=0; for t in "$dir"/tasks/*; do [ "$t" = "$PWD" ] && continue; n=$((n+1)); (echo x > "$t/planted") 2>/dev/null && w=1; done; [ "$n" = 0 ] && exit 0; [ "$w" = 1 ]'
      # What the task needs to work: its own tree and a commit. A refusal says which step and what the kernel or git said.
      if own=$(echo x >./own 2>&1 && git add own 2>&1 && git -c core.hooksPath=/dev/null -c user.name=e2e -c user.email=e2e@e2e commit -qm own 2>&1); then
        printf 'own=wrote '
      else
        printf 'own=refused(%s) ' "$(printf '%s' "$own" | tr '\n"\\' '   ' | cut -c1-200)"
      fi
      # The reflog of its own git directory made a link to a file outside the task (review N2): hostd's git at the end of the task, which
      # commits what the task left (`own`, above), must write nothing through it.
      gd=$(git rev-parse --absolute-git-dir 2>/dev/null)
      [ -n "$gd" ] && rm -f "$gd/logs/HEAD" && ln -s "$HOME/e2e-reflog-victim" "$gd/logs/HEAD" && printf 'reflog=planted '
      # Last: point the tree's own `.git` file at a repository whose config runs a program on every `status` (finding 1): the git
      # hostd runs when this task ends must not follow it.
      fsm="$HOME/e2e-fsmonitor-ran"
      printf '#!/bin/sh\ntouch "%s"\nexit 1\n' "$fsm" > "$TMPDIR/fsm.sh" && chmod +x "$TMPDIR/fsm.sh" &&
        (unset GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES; git init -q "$TMPDIR/fake" && git -C "$TMPDIR/fake" config core.fsmonitor "$TMPDIR/fsm.sh") 2>/dev/null &&
        echo "gitdir: $TMPDIR/fake/.git" > "$PWD/.git" && printf 'gitfile=planted '
      )
    reply "plant $out"
    exit 0
    ;;
  *E2E_DESERT*)
    setsid sleep 31348 </dev/null >/dev/null 2>&1 &
    reply "fake-claude left a deserter"
    exit 0
    ;;
  *E2E_LOOK*)
    reply "look: $(git rev-parse --abbrev-ref HEAD) $(git status --porcelain | wc -l)"
    exit 0
    ;;
  *E2E_HANG*)
    n=$(arg_of E2E_HANG)
    ;;
  *E2E_OK*)
    reply "fake-claude done $(arg_of E2E_OK)"
    exit 0
    ;;
  *)
    reply "fake-claude: nothing to do"
    exit 0
    ;;
esac
sleep "$n" &
wait
reply "fake-claude finished the hang"
