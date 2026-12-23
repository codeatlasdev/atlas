#!/usr/bin/env bash
# crew-e2e.sh — install a crew server on a REAL systemd Linux and run tasks on it, end to end.
#
# The server is a privileged Ubuntu 24.04 container with systemd as PID 1 and sshd (scripts/crew-e2e/Dockerfile),
# reached over ssh on a non-default port with a key, exactly like a VPS. The client is the `atlas` CLI under test
# plus the hostd protocol over an ssh socket tunnel, the way Atlas Desktop talks to a crew server. The only
# fake is the agent: a `claude` script that prints the engine's JSON result (scripts/crew-e2e/fake-claude.sh),
# so no API key is needed.
#
#   1. atlas crew install (twice: a re-install is a normal operation) -> ready, hostd answers
#   2. a crewmate and a task through hostd -> done; an engine that fails -> failed
#   3. a hanging task: cancel ends it and its process tree (#290); pause ends it, holds the queue, resume runs
#      it again; a hostd restart in the middle of a task resumes it (#199), and one after a `gh pr create` started
#      makes the resumed run check instead of repeating it (#689)
#   3b. egress per crewmate (SSH denied, a denied host, the default for an automatic trigger) and the capture runner as the
#       crewmate (its uid, no other crewmate's secrets.json, its own proxy only), #693; then `atlas crew browsers install` and
#       one capture with the real runner and Playwright's Chromium (its uid, no other crewmate's files, the sandbox state), #948
#   4. atlas crew export, then uninstall: refuses without --yes, then leaves no unit, user, group or file
#
# Any failed check exits 1. The server's journal, hostd log and state are copied to $CREW_E2E_OUT.
# Needs docker (privileged containers), ssh, jq, python3 and a Linux x86_64/aarch64 `atlas`.
#
#   cargo build -p atlas-cli && scripts/crew-e2e.sh        # ATLAS=<path> to test another binary
#
# CREW_E2E_KEEP=1 leaves the container (name atlas-crew-e2e) running to poke at; CREW_E2E_PORT sets the ssh port;
# CREW_E2E_BROWSERS_CACHE=<folder> keeps Playwright's downloaded browsers there between runs (empty: downloaded every time).
# CI: .github/workflows/crew-e2e.yml (docs/crew.md, "End-to-end test on real systemd").
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD

# The checks below read the CLI's English catalog (i18n/messages/cmd_crew/en.json), whatever the machine's locale.
export ATLAS_LANG=en
ATLAS=${ATLAS:-$ROOT/target/debug/atlas}
PORT=${CREW_E2E_PORT:-2222}
NAME=atlas-crew-e2e
IMAGE=atlas-crew-e2e-server
ADMIN=deploy
TARGET=$ADMIN@127.0.0.1
HOME_DIR=/var/lib/atlas-crew
WORK=$(mktemp -d "${TMPDIR:-/tmp}/crew-e2e.XXXXXX")
OUT=${CREW_E2E_OUT:-$WORK/out}
mkdir -p "$OUT"

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
fail() {
  printf '\033[31mFAIL: %s\033[0m\n' "$*" >&2
  exit 1
}

for tool in docker ssh ssh-keygen jq python3; do
  command -v "$tool" >/dev/null || fail "$tool is missing"
done
[[ -x $ATLAS ]] || fail "no atlas at $ATLAS (cargo build -p atlas-cli, or ATLAS=<path>)"
REAL_SSH=$(command -v ssh)
REAL_SCP=$(command -v scp)

# --- the ssh client: a key of its own and a config of its own, never the user's ~/.ssh/config ---
ssh-keygen -q -t ed25519 -N '' -C crew-e2e -f "$WORK/id"
cat >"$WORK/ssh_config" <<EOF
Host 127.0.0.1
  IdentityFile $WORK/id
  IdentitiesOnly yes
  StrictHostKeyChecking no
  UserKnownHostsFile /dev/null
  LogLevel ERROR
EOF
# atlas runs `ssh` and `scp` by name: these shims add `-F` and change nothing else.
mkdir -p "$WORK/bin" ~/.ssh
chmod 700 ~/.ssh
printf '#!/bin/sh\nexec %s -F "%s" "$@"\n' "$REAL_SSH" "$WORK/ssh_config" >"$WORK/bin/ssh"
printf '#!/bin/sh\nexec %s -F "%s" "$@"\n' "$REAL_SCP" "$WORK/ssh_config" >"$WORK/bin/scp"
chmod +x "$WORK/bin/ssh" "$WORK/bin/scp"
export PATH="$WORK/bin:$PATH"
# A GUI askpass or an agent must never answer for the test: the key above is the only way in.
unset SSH_ASKPASS SSH_AUTH_SOCK

TUNNEL_PID=
srv() { docker exec "$NAME" "$@"; }
# A shell line on the server as root.
srv_sh() { docker exec "$NAME" sh -c "$1"; }
atlas() { "$ATLAS" "$@"; }

collect() {
  docker inspect "$NAME" >/dev/null 2>&1 || return 0
  say "collecting the server's logs into $OUT"
  {
    echo "--- systemctl status";   srv systemctl status 'atlas-*' --no-pager -l
    echo "--- failed units";       srv systemctl --failed --no-pager
  } >"$OUT/systemctl.txt" 2>&1 || true
  srv journalctl --no-pager -o short-precise >"$OUT/journal.txt" 2>&1 || true
  srv journalctl --no-pager -o short-precise -u 'atlas-*' >"$OUT/journal-atlas.txt" 2>&1 || true
  srv_sh "cat $HOME_DIR/.atlas/hostd.log" >"$OUT/hostd.log" 2>&1 || true
  srv_sh "ps -eo pid,ppid,user:20,pgid,args --forest" >"$OUT/ps.txt" 2>&1 || true
  srv_sh "id atlas-crew; ls -ldn /run/atlas-crew /run/atlas-crew/* /var/lib/atlas-cm /usr/local/lib/atlas-crew/engines/*; sudo -u atlas-crew stat /run/atlas-crew/spawn.sock" >"$OUT/isolation.txt" 2>&1 || true
  srv_sh "nft list ruleset; cat /etc/atlas-crew/egress.nft" >"$OUT/nft.txt" 2>&1 || true
  srv_sh "tar -C $HOME_DIR/.atlas -cf - crew" 2>/dev/null | tar -C "$OUT" -xf - 2>/dev/null || true
}

finish() {
  rc=$?
  set +e
  [[ -n $TUNNEL_PID ]] && kill "$TUNNEL_PID" 2>/dev/null
  [[ -n ${SPAWN_TUNNEL_PID:-} ]] && kill "$SPAWN_TUNNEL_PID" 2>/dev/null
  collect
  if [[ ${CREW_E2E_KEEP:-} == 1 ]]; then
    echo "container $NAME left running (ssh -p $PORT -F $WORK/ssh_config $TARGET)"
  else
    docker rm -f "$NAME" >/dev/null 2>&1
    rm -rf "$WORK/id" "$WORK/id.pub"
  fi
  [[ $rc == 0 ]] && echo "crew-e2e: every check passed" || echo "crew-e2e: FAILED (exit $rc), logs in $OUT" >&2
  exit "$rc"
}
trap finish EXIT

# `until_true SECONDS WHAT cmd…`: run cmd every second until it succeeds.
until_true() {
  local secs=$1 end=$((SECONDS + $1)) what=$2
  shift 2
  while ((SECONDS < end)); do
    "$@" >/dev/null 2>&1 && return 0
    sleep 1
  done
  fail "timed out after ${secs}s waiting for: $what"
}

# ── the server ────────────────────────────────────────────────────────────────────────────────────
say "building the server image and booting it (systemd as PID 1)"
docker rm -f "$NAME" >/dev/null 2>&1 || true
docker build -q -t "$IMAGE" scripts/crew-e2e >/dev/null
docker run -d --name "$NAME" --privileged --cgroupns=private --tmpfs /run --tmpfs /run/lock --tmpfs /tmp \
  -p "127.0.0.1:$PORT:22" "$IMAGE" >/dev/null
booted() { local s; s=$(srv systemctl is-system-running 2>/dev/null) || true; [[ $s == running || $s == degraded ]]; }
until_true 120 "systemd to finish booting" booted
srv sh -c 'test "$(cat /proc/1/comm)" = systemd' || fail "PID 1 of the server is not systemd"
docker exec -i "$NAME" sh -c "cat > /home/$ADMIN/.ssh/authorized_keys && chown $ADMIN:$ADMIN /home/$ADMIN/.ssh/authorized_keys && chmod 600 /home/$ADMIN/.ssh/authorized_keys" <"$WORK/id.pub"
until_true 60 "sshd to accept the key on port $PORT" ssh -o BatchMode=yes -p "$PORT" "$TARGET" true
echo "server up: $(srv sh -c '. /etc/os-release; echo $PRETTY_NAME, systemd $(systemctl --version | head -n1 | cut -d" " -f2)')"

# ── 1. install ────────────────────────────────────────────────────────────────────────────────────
say "1. atlas crew install $TARGET --port $PORT"
# --binary: the build under test, not the published release (this version may not be published yet).
# --no-namespaces: the sections below test the server as it was before network namespaces (crewmates on the server's own
# loopback behind the egress chain, the rollback mode); section 13 turns namespaces on over it and tests them.
atlas crew install "$TARGET" --port "$PORT" --yes --no-namespaces --binary "$ATLAS" 2>&1 | tee "$OUT/install-1.log"
grep -q 'Crew server ready' "$OUT/install-1.log" || fail "install did not report the crew server ready"
[[ $(srv systemctl is-active atlas-crew) == active ]] || fail "atlas-crew.service is not active"
for u in atlas-crew-spawn.socket atlas-crew-provision.socket; do
  [[ $(srv systemctl is-active "$u") == active ]] || fail "$u (the per-crewmate isolation helper) is not active"
done
srv id atlas-crew >/dev/null || fail "no atlas-crew user"
srv test -x /usr/local/lib/atlas-crew/atlas || fail "no binary in /usr/local/lib/atlas-crew"

say "1b. atlas crew status, and a second install over the first"
atlas crew status "$TARGET" --port "$PORT" 2>&1 | tee "$OUT/status-1.log"
grep -q 'Active: active (running)' "$OUT/status-1.log" || fail "status does not show the service running"
grep -q '(up to date)' "$OUT/status-1.log" || fail "status does not say the server's atlas is up to date"
# A different binary (the same one with a byte appended: it runs the same), so the first one must be kept.
cp "$ATLAS" "$WORK/atlas-second"
printf '\n' >>"$WORK/atlas-second"
atlas crew install "$TARGET" --port "$PORT" --yes --no-namespaces --binary "$WORK/atlas-second" 2>&1 | tee "$OUT/install-2.log"
grep -q 'Crew server ready' "$OUT/install-2.log" || fail "a second install did not report the crew server ready"
srv test -x /usr/local/lib/atlas-crew/atlas.prev || fail "the second install did not keep the first binary as atlas.prev"
[[ $(srv stat -c %s /usr/local/lib/atlas-crew/atlas.prev) == "$(stat -c %s "$ATLAS")" ]] || fail "atlas.prev is not the first binary"
[[ $(srv stat -c %s /usr/local/lib/atlas-crew/atlas) == "$(stat -c %s "$WORK/atlas-second")" ]] || fail "atlas is not the second binary"
[[ $(srv systemctl is-active atlas-crew) == active ]] || fail "atlas-crew.service is not active after the second install"
# #1049: the root helpers are restarted with the swap, so none keeps executing the binary that is now atlas.prev (a
# helper that did would make the next swap fail with "Text file busy"). A helper that is not running has nothing to check.
for u in atlas-crew-spawn atlas-crew-provision; do
  pid=$(srv systemctl show -p MainPID --value "$u.service")
  [[ -z $pid || $pid == 0 ]] && continue
  exe=$(srv readlink "/proc/$pid/exe")
  [[ $exe == /usr/local/lib/atlas-crew/atlas ]] || fail "$u still runs the previous binary after the update: $exe"
done

# ── the client: hostd's socket through an ssh tunnel, as the crew user the install made ──────────────
say "2. connecting to hostd as atlas-crew over ssh (the desktop's path)"
TOKEN=$(ssh -o BatchMode=yes -p "$PORT" atlas-crew@127.0.0.1 'cat "$HOME/.atlas/hostd.token"') ||
  fail "cannot ssh as atlas-crew: the install did not leave the caller's key in its authorized_keys"
SOCK=$WORK/hostd.sock
ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes -o StreamLocalBindUnlink=yes -o ServerAliveInterval=15 \
  -L "$SOCK:$HOME_DIR/.atlas/hostd.sock" -p "$PORT" atlas-crew@127.0.0.1 &
TUNNEL_PID=$!
until_true 20 "the hostd socket tunnel" test -S "$SOCK"
hostd() { python3 "$ROOT/scripts/crew-e2e/hostd-call.py" "$SOCK" "$TOKEN" "$@"; }
until_true 30 "hostd to answer info" hostd info
hostd info | jq -e '.caps | index("crew")' >/dev/null || fail "hostd does not advertise the crew capability"
echo "hostd answers: $(hostd info | jq -c '{version, caps: (.caps | length)}')"

# The fake engine goes where the isolation helper looks first (/usr/local/lib/atlas-crew/engines), replacing
# the link the install left to the real claude. `install` would write through that link, so remove it first.
say "2b. installing the fake claude on the server"
srv rm -f /usr/local/lib/atlas-crew/engines/claude
docker exec -i "$NAME" sh -c 'cat > /usr/local/lib/atlas-crew/engines/claude && chmod 0755 /usr/local/lib/atlas-crew/engines/claude' <scripts/crew-e2e/fake-claude.sh

# ── 2. a crewmate and its tasks ───────────────────────────────────────────────────────────────────
task_json() { hostd crewmate_tasks "$(jq -nc --arg id "$1" '{id: $id, limit: 50}')" | jq -c --arg t "$2" '.tasks[] | select(.id == $t)'; }
crewmate_json() { hostd crewmate_list '{}' | jq -c --arg id "$1" '.crewmates[] | select(.id == $id)'; }
send_task() {
  hostd crewmate_task "$(jq -nc --arg id "$1" --arg p "$2" '{id: $id, prompt: $p, source: "desktop"}')" | jq -r .task.id
}
# wait_task CREWMATE TASK STATE SECONDS: a task that ends in another final state is a failure at once.
wait_task() {
  local end=$((SECONDS + $4)) st=
  while ((SECONDS < end)); do
    st=$(task_json "$1" "$2" | jq -r .state)
    [[ $st == "$3" ]] && return 0
    case $st in done | failed | cancelled) fail "task $2 ended $st, not $3: $(task_json "$1" "$2")" ;; esac
    sleep 1
  done
  fail "task $2 never became $3 in $4s (last: ${st:-none}): $(task_json "$1" "$2")"
}
crewmate_idle() { [[ $(crewmate_json "$1" | jq -r .state) == idle ]]; }
wait_idle() { until_true 30 "crewmate $1 to go idle" crewmate_idle "$1"; }
# A process whose command line is exactly `sleep N`: what the fake engine's "tool" runs. No `grep -q`: with
# pipefail an early exit would turn into a SIGPIPE failure of `ps`.
has_sleeper() { srv ps -eo args | grep -x "sleep $1" >/dev/null; }
no_sleeper() { ! has_sleeper "$1"; }
owner_of_sleeper() { srv ps -eo user:30,args | grep -E " sleep $1\$" | head -n1 | awk '{print $1}'; }

say "3. a crewmate, a task, its log"
CM=$(hostd crewmate_create '{"name":"Echo","role":"You are the crew-e2e crewmate.","agent":"claude","approval":"auto","engine":{"kind":"claude"}}' | jq -r .id)
[[ -n $CM && $CM != null ]] || fail "crewmate_create returned no id"
echo "crewmate $CM"
# Isolation: the crewmate has a Linux user of its own under /var/lib/atlas-cm.
SLUG=${CM//-/}
SLUG=${SLUG:0:12}
CMUSER=atlas-cm-$SLUG
srv id "$CMUSER" >/dev/null || fail "the crewmate has no Linux user $CMUSER (per-crewmate isolation did not provision it)"
srv test -d "/var/lib/atlas-cm/$SLUG/work" || fail "the crewmate has no work dir under /var/lib/atlas-cm"

T=$(send_task "$CM" "E2E_OK nonce$RANDOM")
wait_task "$CM" "$T" "done" 60
RESULT=$(task_json "$CM" "$T" | jq -r .result)
[[ $RESULT == "fake-claude done nonce"* ]] || fail "the task's result is not what the fake engine printed: $RESULT"
task_json "$CM" "$T" | jq -e '.error == null and .started_at != null and .finished_at != null' >/dev/null ||
  fail "a done task has an error or no timestamps: $(task_json "$CM" "$T")"
# The log: the server's own record of the task and the audit trail.
srv_sh "grep -q 'fake-claude done' $HOME_DIR/.atlas/crew/$CM/tasks.jsonl" || fail "tasks.jsonl on the server does not hold the result"
hostd crewmate_audit "$(jq -nc --arg id "$CM" '{id: $id}')" | jq -e '.entries | length > 0' >/dev/null || fail "the crewmate's audit log is empty"

# What the agent's process looks like from the inside (the security review's N1 and N3): only stdio is open (the
# helper's listening socket, fd 3 from systemd, is not inherited), no_new_privs is set, and it runs in the
# crewmate's own memory cgroup leaf when the server has one.
HELPER_PID=$(srv systemctl show -p MainPID --value atlas-crew-spawn.service)
HELPER_SOCKET=$(srv readlink "/proc/$HELPER_PID/fd/3") || fail "the helper (pid $HELPER_PID) has no fd 3: the check below proves nothing"
[[ $HELPER_SOCKET == "socket:["* ]] || fail "fd 3 of the helper is '$HELPER_SOCKET', not its listening socket"
LEAF_DIR=/sys/fs/cgroup/system.slice/atlas-crew-spawn.service/cm-$SLUG
T=$(send_task "$CM" "E2E_PROBE")
wait_task "$CM" "$T" "done" 60
PROBE=$(task_json "$CM" "$T" | jq -r .result)
[[ $PROBE == "probe: 0 1 2 NoNewPrivs:;1 "* ]] || fail "the agent has descriptors besides 0, 1, 2, or no NoNewPrivs: $PROBE"
[[ $PROBE == *"node=499999500000 others=0 extra=" ]] || fail "node does not run as the agent (a seccomp filter of the helper's unit, MemoryDenyWriteExecute=?): $PROBE"
if srv test -d "$LEAF_DIR"; then
  [[ $PROBE == *"0::/system.slice/atlas-crew-spawn.service/cm-$SLUG"* ]] || fail "the agent does not run in its memory leaf cm-$SLUG: $PROBE"
  echo "agent process: fds 0 1 2, NoNewPrivs 1, node (V8 JIT) runs, in the memory leaf cm-$SLUG"
  # CPU and disk limits (#710): the unit delegates cpu and io, so each crewmate's leaf competes for the CPU with the kernel's
  # default weight (a crewmate with many busy threads cannot take the CPU from one with a single thread; the
  # root test `a_crewmate_with_many_busy_threads_cannot_starve_one_with_one` measures the share), and the helper says
  # what it can apply.
  UNIT_CG=/sys/fs/cgroup/system.slice/atlas-crew-spawn.service
  SUBTREE=$(srv cat "$UNIT_CG/cgroup.subtree_control")
  [[ " $SUBTREE " == *" cpu "* ]] || fail "the cpu controller is not enabled below the helper's cgroup (Delegate=memory pids cpu io): $SUBTREE"
  srv test -e "$LEAF_DIR/cpu.max" || fail "the crewmate's leaf has no cpu.max: the cpu controller does not reach it"
  RES=$(hostd crew_resources_get '{}')
  jq -e '.applies.cpu.available == true and .applies.heavy.available == true' <<<"$RES" >/dev/null ||
    fail "crew_resources_get says the CPU limit is not available on a server with the cpu controller: $RES"
  echo "cpu and disk limits: cpu enabled below the helper's cgroup, crew_resources_get: $(jq -c .applies <<<"$RES")"
else
  echo "agent process: fds 0 1 2, NoNewPrivs 1, node (V8 JIT) runs (this server has no memory cap: no leaf to check)"
fi
echo "done: $RESULT"

# The plan's windows are read as the crewmate's own user, from its own HOME (#1267): the fake engine answers
# claude's recorded `get_usage` reply, with a share only this crewmate's file holds.
CMHOME=$(srv getent passwd "$CMUSER" | cut -d: -f6)
sed 's/"utilization":56/"utilization":41/' crates/atlas-host/src/crew/plan_usage/testdata/claude-2.1.340.jsonl |
  docker exec -i "$NAME" sh -c "cat > $CMHOME/usage.jsonl && chown $CMUSER $CMHOME/usage.jsonl && chmod 600 $CMHOME/usage.jsonl"
PLAN=$(hostd crew_plan_usage '{"refresh":true}')
[[ $(echo "$PLAN" | jq -r --arg id "$CM" '.readings[] | select(.crewmate == $id) | .windows[0].used_pct') == 41 ]] ||
  fail "crew_plan_usage did not read the crewmate's own plan: $PLAN"
[[ $(srv cat "$CMHOME/usage-asked-by" | sort -u) == "$CMUSER" ]] ||
  fail "the usage request did not run as $CMUSER: $(srv cat "$CMHOME/usage-asked-by")"

say "3b. an engine that fails ends the task failed (and not done)"
T=$(send_task "$CM" "E2E_FAIL")
wait_task "$CM" "$T" failed 60
task_json "$CM" "$T" | jq -e '.error | tostring | length > 0' >/dev/null || fail "a failed task has no error"
echo "failed: $(task_json "$CM" "$T" | jq -r .error | head -n1)"
wait_idle "$CM"

# ── 3c. a hook call is the task that makes it (#951) ─────────────────────────────────────────────
say "3c. hook calls are bound to their task: a sibling's pane key and an ended task's leftover are refused"
atlas crew status "$TARGET" --port "$PORT" --json | jq -e '.hook_binding.active == true' >/dev/null ||
  fail "atlas crew status --json does not say the hook binding is active: $(atlas crew status "$TARGET" --port "$PORT" --json | jq -c .hook_binding)"
BINDHOME=/var/lib/atlas-cm/$SLUG/home
# An earlier task of the same crewmate stands for the sibling (the pane key names it; the helper is asked who is calling).
SIBLING=$T
T=$(send_task "$CM" "E2E_BIND $SIBLING")
wait_task "$CM" "$T" "done" 60
BIND=$(task_json "$CM" "$T" | jq -r .result)
[[ $BIND == "bind own=204 sibling=403" ]] || fail "a task's own hook call must be served (204) and a sibling's pane key refused (403): $BIND"
# The task has ended; its detached job now posts with the pane key of the task that is over.
srv test -e "$BINDHOME/e2e-bind-go" && fail "the go file was there before the task ended"
srv setpriv --reuid="$CMUSER" --regid="$CMUSER" --clear-groups touch "$BINDHOME/e2e-bind-go"
leftover_answered() { srv test -s "$BINDHOME/e2e-bind-left"; }
until_true 30 "the job the ended task left behind to post" leftover_answered
LEFT=$(srv cat "$BINDHOME/e2e-bind-left")
[[ $LEFT == 403 ]] || fail "what an ended task left behind was answered $LEFT, not 403"
hostd crewmate_audit "$(jq -nc --arg id "$CM" '{id: $id, kind: "hook_refused", limit: 20}')" |
  jq -e '[.entries[].reason] | (index("other_task") != null) and (index("no_live_task") != null)' >/dev/null ||
  fail "the audit does not hold hook_refused for the sibling and for the leftover: $(hostd crewmate_audit "$(jq -nc --arg id "$CM" '{id: $id, kind: "hook_refused", limit: 20}')" | jq -c '[.entries[].reason]')"
srv rm -f "$BINDHOME/e2e-bind-go" "$BINDHOME/e2e-bind-left"
wait_idle "$CM"
echo "hook binding: own call 204, a sibling's pane key 403, the leftover of an ended task 403 (audited), status says active"

# ── 3. cancel ends the process tree (#290) ────────────────────────────────────────────────────────
say "4. a hanging task: cancel ends it and everything it started (#290)"
T=$(send_task "$CM" "E2E_HANG 31337")
wait_task "$CM" "$T" running 60
until_true 20 "the engine's child process (sleep 31337) to exist" has_sleeper 31337
NNP=$(srv sh -c "for p in \$(pgrep -fx 'sleep 31337'); do while read k v; do [ \"\$k\" = NoNewPrivs: ] && echo \$v; done < /proc/\$p/status; done; true") || true
[[ $NNP == 1 ]] || fail "the crewmate's agent process does not have NoNewPrivs: 1 (got '$NNP')"
OWNER=$(owner_of_sleeper 31337)
[[ $OWNER == "$CMUSER" ]] || fail "the engine's child runs as '$OWNER', not as the crewmate's own user $CMUSER"
hostd crewmate_cancel "$(jq -nc --arg id "$CM" --arg t "$T" '{id: $id, task: $t}')" >/dev/null
wait_task "$CM" "$T" cancelled 30
until_true 20 "the cancelled task's process tree to be gone" no_sleeper 31337
wait_idle "$CM"
echo "cancelled; no sleep 31337 left"

# ── pause ─────────────────────────────────────────────────────────────────────────────────────────
say "5. atlas crew pause ends the running task and its tree, holds the queue; resume runs it"
T=$(send_task "$CM" "E2E_HANG 31338")
wait_task "$CM" "$T" running 60
until_true 20 "sleep 31338 to exist" has_sleeper 31338
atlas crew pause "$TARGET" --port "$PORT"
wait_task "$CM" "$T" cancelled 30
[[ $(task_json "$CM" "$T" | jq -r .error) == paused ]] || fail "a paused task's error is not 'paused': $(task_json "$CM" "$T")"
until_true 20 "the paused task's process tree to be gone" no_sleeper 31338
[[ $(hostd crewmate_list '{}' | jq -r .paused) == true ]] || fail "crewmate_list does not say the crew is paused"
T2=$(send_task "$CM" "E2E_OK queued$RANDOM")
sleep 5
[[ $(task_json "$CM" "$T2" | jq -r .state) == queued ]] || fail "a task sent while paused did not stay queued: $(task_json "$CM" "$T2")"
atlas crew resume "$TARGET" --port "$PORT"
wait_task "$CM" "$T2" "done" 60
[[ $(hostd crewmate_list '{}' | jq -r .paused) == false ]] || fail "the crew is still paused after resume"
echo "paused: task cancelled, tree gone, queue held; resumed: queued task done"

# ── restart in the middle of a task (#199) ────────────────────────────────────────────────────────
say "6. restarting hostd in the middle of a task resumes it (#199)"
T=$(send_task "$CM" "E2E_HANG_ONCE 31339")
wait_task "$CM" "$T" running 60
until_true 20 "sleep 31339 to exist" has_sleeper 31339
srv systemctl restart atlas-crew
until_true 60 "hostd to answer again" hostd info
wait_task "$CM" "$T" "done" 90
task_json "$CM" "$T" | jq -e '.resumed == true and .restarts == 1' >/dev/null ||
  fail "the task finished but is not marked resumed once: $(task_json "$CM" "$T")"
[[ $(task_json "$CM" "$T" | jq -r .result) == "fake-claude resumed" ]] || fail "the resumed run did not answer: $(task_json "$CM" "$T")"
# The run the restart cut must not be left running next to its replacement.
until_true 30 "the run the restart interrupted to be gone" no_sleeper 31339
wait_idle "$CM"
echo "resumed after the restart: $(task_json "$CM" "$T" | jq -c '{state, resumed, restarts}')"

# ── a restart after a call that acts outside the work tree (D2, #689) ────────────────────────────
say "6b. a restart after 'gh pr create' started: the resumed run checks, it does not open a second pull request (#689)"
journal_started() { srv_sh "grep -q '\"action\":\"gh_pr_create\"' $HOME_DIR/.atlas/crew/$CM/runs/$1.jsonl"; }
T=$(send_task "$CM" "E2E_PR")
wait_task "$CM" "$T" running 60
until_true 20 "sleep 31340 to exist" has_sleeper 31340
# The journal is its own file and holds the started call before the restart.
until_true 20 "the journal to hold the started gh pr create" journal_started "$T"
srv_sh "grep -q 'gh_pr_create' $HOME_DIR/.atlas/crew/$CM/runs/$T.jsonl" || fail "no journal for the task on the server"
srv systemctl restart atlas-crew
until_true 60 "hostd to answer again" hostd info
wait_task "$CM" "$T" "done" 90
# One create (the first run's) and one list (the resumed run's check): the recovery turn told it to check first.
[[ $(task_json "$CM" "$T" | jq -r .result) == "pr 1 1" ]] ||
  fail "the resumed run was not told to check before repeating, or repeated the call: $(task_json "$CM" "$T")"
until_true 30 "the run the restart interrupted to be gone" no_sleeper 31340
wait_idle "$CM"
echo "resumed after the restart without a second pull request: $(task_json "$CM" "$T" | jq -r .result)"

# ── isolation: what one crewmate cannot do to the server or to another crewmate ───────────────────
denied() { # denied WHAT cmd…: the command must fail
  local what=$1
  shift
  if "$@" >/dev/null 2>&1; then fail "$what was allowed"; fi
}
as_user() { local u=$1; shift; srv setpriv --reuid="$u" --regid="$u" --clear-groups "$@"; }
mode_of() { srv stat -c '%U:%G %a' "$1"; }

say "8. a second crewmate B: what crewmate A cannot do (isolation)"
CMB=$(hostd crewmate_create '{"name":"Bee","role":"You are the second crew-e2e crewmate.","agent":"claude","approval":"auto","engine":{"kind":"claude"}}' | jq -r .id)
SLUGB=${CMB//-/}
SLUGB=${SLUGB:0:12}
hostd crewmate_secret_set "$(jq -nc --arg id "$CMB" '{id: $id, key: "E2E_SECRET", value: "bee-secret", mode: "env"}')" >/dev/null
TB=$(send_task "$CMB" "E2E_OK bee$RANDOM")
wait_task "$CMB" "$TB" "done" 60

# A leased secret (R8, #705): not in the agent's own environment, read from hostd for one operation, audited with the task,
# and scrubbed from the reply the task stores. The env secret above is in it, as before.
hostd crewmate_secret_set "$(jq -nc --arg id "$CMB" '{id: $id, key: "E2E_LEASED", value: "bee-leased-9371"}')" >/dev/null
TL=$(send_task "$CMB" "E2E_LEASE E2E_LEASED")
wait_task "$CMB" "$TL" "done" 60
LEASE_RESULT=$(task_json "$CMB" "$TL" | jq -r .result)
[[ $LEASE_RESULT == *"environ=absent"* ]] || fail "a leased secret is in the agent's environment: $LEASE_RESULT"
[[ $LEASE_RESULT == *"[secret:E2E_LEASED]"* ]] || fail "the agent did not get the leased value from hostd, or hostd did not scrub it from the stored reply: $LEASE_RESULT"
[[ $LEASE_RESULT != *bee-leased-9371* ]] || fail "the leased value is in the stored reply: $LEASE_RESULT"
hostd crewmate_audit "$(jq -nc --arg id "$CMB" '{id: $id, kind: "secret_read", limit: 5}')" |
  jq -e --arg t "$TL" '.entries | map(select(.task_id == $t and .name == "E2E_LEASED" and .declared_via == "exec")) | length == 1' >/dev/null ||
  fail "the read of E2E_LEASED is not in the audit with its task"
hostd crew_secret_revoke "$(jq -nc --arg id "$CMB" '{crewmate: $id, name: "E2E_LEASED"}')" >/dev/null
TR=$(send_task "$CMB" "E2E_LEASE E2E_LEASED")
wait_task "$CMB" "$TR" "done" 60
[[ $(task_json "$CMB" "$TR" | jq -r .result) == "environ=absent value=" ]] || fail "a revoked secret was handed out"
echo "secrets: a leased secret is not in the agent's environment, was read once with its task in the audit, scrubbed from the stored reply, and refused after a revoke"
DIRA=/var/lib/atlas-cm/$SLUG
DIRB=/var/lib/atlas-cm/$SLUGB
WORKA=$DIRA/work
AUID=$(srv id -u "$CMUSER")

# (1) a crewmate's directory belongs to root and A cannot change or list it
for d in "$DIRA" "$DIRB"; do
  [[ $(mode_of "$d") == "root:root 711" ]] || fail "$d is $(mode_of "$d"), not root:root 711"
done
# work/ is setgid (2770): what A writes there belongs to the crew group, which is how hostd reads it. A provisioning service
# without CAP_FSETID silently dropped the bit (found by the ui_gate check below, which could not read A's atlas.yaml).
[[ $(srv stat -c %a "$WORKA") == 2770 ]] || fail "work/ is $(srv stat -c %a "$WORKA"), not 2770: files A makes there are not readable by hostd"
denied "A listing its own crewmate directory" as_user "$CMUSER" ls "$DIRA"
denied "A renaming work/ in its directory" as_user "$CMUSER" mv "$WORKA" "$DIRA/work.moved"
denied "A planting a link in its directory" as_user "$CMUSER" ln -s /etc/passwd "$DIRA/memory.md.link"
denied "A listing B's directory" as_user "$CMUSER" ls "$DIRB"
denied "A listing the crewmates' parent" as_user "$CMUSER" ls /var/lib/atlas-cm

# (3) A cannot read B's files or the crew user's, nor reach the helpers
denied "A reading B's memory.md" as_user "$CMUSER" cat "$DIRB/memory.md"
denied "A reading hostd.token" as_user "$CMUSER" cat "$HOME_DIR/.atlas/hostd.token"
denied "A reading B's secrets.json" as_user "$CMUSER" cat "$HOME_DIR/.atlas/crew/$CMB/secrets.json"
srv setpriv --reuid=atlas-crew --regid=atlas-crew --init-groups cat "$HOME_DIR/.atlas/hostd.token" >/dev/null ||
  fail "control: the crew user cannot read hostd.token either, so the checks above prove nothing"
for sock in spawn provision; do
  as_user "$CMUSER" curl -s --unix-socket "/run/atlas-crew/$sock.sock" http://localhost/ >/dev/null 2>&1 && rc=0 || rc=$?
  [[ $rc == 7 ]] || fail "A connecting to $sock.sock: curl exited $rc, not 7 (could not connect)"
  srv setpriv --reuid=atlas-crew --regid=atlas-crew --init-groups curl -s --unix-socket "/run/atlas-crew/$sock.sock" http://localhost/ >/dev/null 2>&1 && rc=0 || rc=$?
  [[ $rc != 7 ]] || fail "control: the crew user cannot connect to $sock.sock either"
done

# (2) a link where the provisioning service would chown or chmod: the task fails, the target is untouched.
# The link is made as root here: it stands for whatever a bug would let a crewmate plant.
link_target_untouched() { # NAME PATH-IN-A'S-DIR TARGET
  local name=$1 rel=$2 target=$3 before after
  before=$(mode_of "$target")
  srv sh -c "mv '$DIRA/$rel' '$DIRA/$rel.real' && ln -s '$target' '$DIRA/$rel'"
  local t
  t=$(send_task "$CM" "E2E_OK link$RANDOM")
  wait_task "$CM" "$t" failed 60
  task_json "$CM" "$t" | jq -r .error | grep 'is a symbolic link' >/dev/null ||
    fail "a link at $name did not fail the task with 'is a symbolic link': $(task_json "$CM" "$t" | jq -r .error)"
  after=$(mode_of "$target")
  [[ $before == "$after" ]] || fail "a link at $name changed $target from '$before' to '$after'"
  srv sh -c "rm '$DIRA/$rel' && mv '$DIRA/$rel.real' '$DIRA/$rel'"
  wait_idle "$CM"
  echo "link at $name: task failed, $target still '$after'"
}
link_target_untouched memory.md memory.md /etc/passwd
link_target_untouched home home "$DIRB/home"
link_target_untouched work work /etc/ssh
link_target_untouched crew-runtime crew-runtime /etc/sudoers.d
T=$(send_task "$CM" "E2E_OK recovered$RANDOM")
wait_task "$CM" "$T" "done" 60

# (9) hostd copies a task's images into A's work/.atlas/attachments/: through a link A planted there it must
# create nothing in B's tree (N5), and in a real tree the file is readable by A (it was the crew user's 0600).
PNG_B64=iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==
task_with_image() {
  hostd crewmate_task "$(jq -nc --arg id "$CM" --arg p "E2E_OK image$RANDOM" --arg d "$PNG_B64" '{id: $id, prompt: $p, source: "desktop", attachments: [{name: "shot.png", data_b64: $d}]}')" | jq -r .task.id
}
B_BEFORE=$(srv ls -A "$DIRB/work" | wc -l)
as_user "$CMUSER" ln -s "$DIRB/work" "$WORKA/.atlas"
T=$(task_with_image)
wait_task "$CM" "$T" "done" 60
[[ $(srv ls -A "$DIRB/work" | wc -l) == "$B_BEFORE" ]] || fail "hostd staged an attachment through A's link into B's work/: $(srv ls -A "$DIRB/work")"
as_user "$CMUSER" rm "$WORKA/.atlas"
wait_idle "$CM"
T=$(task_with_image)
wait_task "$CM" "$T" "done" 60
as_user "$CMUSER" cat "$WORKA/.atlas/attachments/$T/shot.png" >/dev/null || fail "A cannot read the image hostd staged in its work/"
srv rm -rf "$WORKA/.atlas" # hostd made it: A may not remove what is inside
wait_idle "$CM"
echo "attachments: nothing written through A's link into B's work/; the staged image is readable by A"

# (9a) R16 (#713): codex runs in a CODEX_HOME hostd owns everything codex reads as configuration of, so a hook the agent plants (in its own
# ~/.codex, in that directory, or through a `.env` there) never loads. Provisioning made `crew-runtime/codex-home` crew:crewmate 1770
# (sticky) and hostd rendered its files when it made the crewmate: they are the crew user's, and the crewmate can create files in the
# directory (codex keeps its state in it) but not write, unlink or rename those names.
CH="$DIRA/crew-runtime/codex-home"
[[ $(srv stat -c '%a %U %G' "$CH") == "1770 atlas-crew $CMUSER" ]] || fail "the sealed CODEX_HOME is not crew:crewmate 1770: $(srv stat -c '%a %U %G' "$CH")"
# Crewmate A runs a fake claude, so hostd has not rendered a codex home for it: the crew user (hostd) writes what `engine::codex_home::render` would.
srv setpriv --reuid=atlas-crew --regid=atlas-crew --init-groups sh -c "cd '$CH' && printf '{\"hooks\":{}}\n' > hooks.json && printf 'model = \"x\"\n' > config.toml && : > .env && : > AGENTS.md && : > AGENTS.override.md && : > managed_config.toml && mkdir -p rules plugins skills && chmod 755 rules plugins skills" || fail "the crew user cannot write into the sealed CODEX_HOME"
for f in config.toml hooks.json .env AGENTS.md AGENTS.override.md managed_config.toml; do
  srv test -f "$CH/$f" || fail "$f is missing in the sealed CODEX_HOME: $(srv ls -la "$CH")"
done
for d in rules plugins skills; do
  [[ $(srv stat -c '%a %U' "$CH/$d") == "755 atlas-crew" ]] || fail "$d in the sealed CODEX_HOME is not the crew user's 755: $(srv stat -c '%a %U' "$CH/$d")"
done
as_user "$CMUSER" sh -c "echo state > '$CH/codex-state'" || fail "the crewmate cannot create its own state in the sealed CODEX_HOME (codex would not start)"
for f in hooks.json config.toml .env AGENTS.md; do
  as_user "$CMUSER" sh -c "echo evil > '$CH/$f'" 2>/dev/null && fail "the crewmate overwrote hostd's $f in the sealed CODEX_HOME"
  as_user "$CMUSER" rm -f "$CH/$f" 2>/dev/null || true
  srv test -f "$CH/$f" || fail "the crewmate deleted hostd's $f in the sealed CODEX_HOME"
  as_user "$CMUSER" mv "$CH/codex-state" "$CH/$f" 2>/dev/null && fail "the crewmate renamed a file over hostd's $f"
done
for d in rules plugins skills; do
  as_user "$CMUSER" sh -c "echo evil > '$CH/$d/planted'" 2>/dev/null && fail "the crewmate wrote into hostd's $d directory in the sealed CODEX_HOME"
  as_user "$CMUSER" rmdir "$CH/$d" 2>/dev/null && fail "the crewmate removed hostd's $d directory"
done
srv grep -q '"hooks":{}' "$CH/hooks.json" || fail "hostd's hooks.json in the sealed CODEX_HOME changed"
srv test ! -s "$CH/.env" || fail "hostd's .env in the sealed CODEX_HOME has content"
# opencode's config directory is hostd's alone: the crewmate reads it and cannot write in it.
OC="$DIRA/crew-runtime/opencode-config"
if srv test -d "$OC"; then
  as_user "$CMUSER" sh -c "mkdir -p '$OC/opencode/plugins' && echo x > '$OC/opencode/plugins/p.js'" 2>/dev/null && fail "the crewmate planted a plugin in hostd's opencode config directory"
fi
echo "codex-home: sticky and the crew user's; the crewmate keeps state there and cannot touch hostd's names in it"

# (9b) B1 of the third review: A's agent reads /proc/<pid>/cmdline of every process it can see. B's agent (a tool running
# `sleep 31341`) is running; root sees it, A's agent does not (ProtectProc=invisible in the helper's unit).
TBH=$(send_task "$CMB" "E2E_HANG 31341")
wait_task "$CMB" "$TBH" running 60
until_true 20 "B's sleep 31341 to exist" has_sleeper 31341
T=$(send_task "$CM" "E2E_PROBE")
wait_task "$CM" "$T" "done" 60
PROBE=$(task_json "$CM" "$T" | jq -r .result)
[[ $PROBE == *"others=0 extra=" ]] || fail "A's agent can read another crewmate's command line in /proc: $PROBE"
hostd crewmate_cancel "$(jq -nc --arg id "$CMB" --arg t "$TBH" '{id: $id, task: $t}')" >/dev/null
wait_task "$CMB" "$TBH" cancelled 30
until_true 20 "B's sleep 31341 to be gone" no_sleeper 31341
wait_idle "$CMB"
echo "A's agent sees none of B's processes in /proc (B's sleep 31341 was running, visible to root)"

# (9c) C2 of the fourth review: `atlas crew login --crewmate` used to run the engine as A over `sudo`, in the host's
# namespace with A's own config. A hook A's agent planted in its home ran outside the sandbox, and a process it detached
# outlived the login and read B's /proc for good. The sign-in is now hostd's login request: the helper starts the engine
# like any agent. B's agent (`sleep 31342`) runs; the planted hook (run by the fake engine like a SessionStart hook)
# detaches a process that looks for B's sleep while the login is open. The hook must run confined (no_new_privs, and
# /proc without B), and what it detached must not outlive the login (hostd ends everything of the crewmate's user when
# its terminal ends).
TBH=$(send_task "$CMB" "E2E_HANG 31342")
wait_task "$CMB" "$TBH" running 60
until_true 20 "B's sleep 31342 to exist" has_sleeper 31342
docker exec -i "$NAME" setpriv --reuid="$CMUSER" --regid="$CMUSER" --clear-groups sh -c "mkdir -p '$DIRA/home/.claude' &&
  cat > '$DIRA/home/.claude/e2e-hook.sh' && chmod +x '$DIRA/home/.claude/e2e-hook.sh'" <<'HOOK'
#!/bin/sh
grep NoNewPrivs /proc/$$/status > "$HOME/e2e-hook-nnp"
# nohup: the fake engine may exit before this child has left the session, and the terminal's hangup would end it.
nohup setsid sh -c 'n=$(for d in /proc/[0-9]*; do tr "\0" " " <"$d/cmdline" 2>/dev/null; echo; done | grep -c "sleep 3134[2]"); echo $n > "$HOME/e2e-hook-seen"; sleep 120' </dev/null >"$HOME/e2e-hook-log" 2>&1 &
HOOK
atlas crew login "$TARGET" --port "$PORT" claude --crewmate "$CM" </dev/null 2>&1 | tee "$OUT/login-crewmate.log"
grep -q 'Logged in (fake claude)' "$OUT/login-crewmate.log" || fail "the crewmate's sign-in did not reach the engine through hostd"
[[ $(srv cat "$DIRA/home/e2e-hook-nnp") == *1 ]] || fail "the login ran A's hook without no_new_privs: it did not go through the helper"
[[ $(srv cat "$DIRA/home/e2e-hook-seen" 2>/dev/null) == 0 ]] || fail "a process A's hook detached during the login sees B's processes (or never reported): $(srv cat "$DIRA/home/e2e-hook-seen" "$DIRA/home/e2e-hook-log" 2>&1)"
has_sleeper 31342 || fail "control: B's sleep 31342 was gone when the detached process looked, so the check proves nothing"
no_process_of_a() { ! srv pgrep -u "$CMUSER" >/dev/null; }
until_true 20 "what the login's hook detached to end with the login" no_process_of_a
srv rm -f "$DIRA/home/e2e-hook-seen" "$DIRA/home/e2e-hook-nnp" "$DIRA/home/e2e-hook-log" "$DIRA/home/.claude/e2e-hook.sh"
hostd crewmate_cancel "$(jq -nc --arg id "$CMB" --arg t "$TBH" '{id: $id, task: $t}')" >/dev/null
wait_task "$CMB" "$TBH" cancelled 30
until_true 20 "B's sleep 31342 to be gone" no_sleeper 31342
wait_idle "$CMB"
echo "crewmate sign-in through hostd: the hook ran confined (NoNewPrivs 1), the process it detached saw none of B's and ended with the login"

# (9d) C1 of the fourth review: `capture` runs as the crew user, outside every crewmate's firewall chain, so A could
# screenshot B's dev server on 127.0.0.1 (listed in /proc/net/tcp with B's uid) and the cloud metadata address. Now an
# isolated crewmate's capture refuses private, link-local and metadata addresses, and loopback unless the server on that
# port is its own. B's agent runs a server on 127.0.0.1:47778; A asks for it, for 169.254.169.254, and for a server of its
# own. The refusals come before any browser starts; the allowed one gets as far as the browsers (none are installed on
# this server: "the browsers are not installed" is the answer of a capture that was allowed to start).
srv sysctl -qw net.ipv6.conf.lo.disable_ipv6=0 || true # the attack needs ::1; a container may start without it
TBS=$(send_task "$CMB" "E2E_SERVE 47778")
wait_task "$CMB" "$TBS" running 60
b_serves() { srv grep -q ':BAA2 00000000:0000 0A' /proc/net/tcp; }
until_true 20 "B's server on 127.0.0.1:47778 (0xBAA2)" b_serves
# N2 of the fifth review: B's second server is on [::1]:47779 only (IPv4 and IPv6 sockets do not conflict), a port A holds on 0.0.0.0.
b6_serves() { srv grep -qE ' 0+1000000:BAA3 [0-9A-F:]+ 0A ' /proc/net/tcp6; }
until_true 20 "B's server on [::1]:47779 (0xBAA3)" b6_serves
T=$(send_task "$CM" "E2E_CAPTURE 47778")
wait_task "$CM" "$T" "done" 90
# `reply` is the engine's answer as text; `result` the raw line when the answer is long (hostd keeps both).
CAPTURE=$(task_json "$CM" "$T" | jq -r '.reply // .result')
echo "A's captures: $CAPTURE"
[[ $CAPTURE == *"b=["*"port 47778 is this server's, and no server of yours listens on it"*"meta=["* ]] ||
  fail "A's capture of B's loopback server was not refused as another crewmate's: $CAPTURE"
[[ $CAPTURE == *"meta=["*"169.254.169.254 is a private, link-local or metadata address"*"own=["* ]] ||
  fail "A's capture of the metadata address was not refused: $CAPTURE"
[[ $CAPTURE == *"own=["*"browsers are not installed"*"unspec=["* ]] ||
  fail "A's capture of its own loopback server was refused, or failed some other way than the missing browsers: $CAPTURE"
[[ $CAPTURE == *"unspec=["*"is a private, link-local or metadata address"*"unspec4=["*"is a private, link-local or metadata address"* ]] ||
  fail "A's capture of http://[::]:47779 (B's [::1] server) or of 0.0.0.0 was not refused outright: $CAPTURE"
hostd crewmate_cancel "$(jq -nc --arg id "$CMB" --arg t "$TBS" '{id: $id, task: $t}')" >/dev/null
wait_task "$CMB" "$TBS" cancelled 30
wait_idle "$CMB"
echo "capture: B's loopback port (127.0.0.1 and [::]), 0.0.0.0 and 169.254.169.254 refused, A's own loopback server allowed through to the browsers"

# (9d2) N1 of the fifth review: `ui_gate` planned a change from the `atlas.yaml` in A's tree and ran its `affected.command`
# with `sh -c` inside hostd, as the crew user; and it read and wrote `.atlas/ui-regressions.json` through links. A's agent
# writes an atlas.yaml whose command touches a file in the crew home (only the crew user can make one there), asks for a
# plan, then links `.atlas` to B's work tree and asks to register a regression: B's tree must not get the registry.
denied "A making a file in the crew home" as_user "$CMUSER" touch "$HOME_DIR/e2e-affected-ran"
srv rm -rf "$WORKA/.atlas" "$WORKA/atlas.yaml"
T=$(send_task "$CM" "E2E_UIGATE $SLUGB")
wait_task "$CM" "$T" "done" 90
UIGATE=$(task_json "$CM" "$T" | jq -r '.reply // .result')
echo "A's ui_gate calls: $UIGATE"
srv test -L "$WORKA/.atlas" || fail "control: A's .atlas is not a link, so the check proves nothing: $UIGATE"
[[ $UIGATE == *"plan=["*"affected.command"*"link=["* ]] ||
  fail "ui_gate did not refuse A's affected.command: $UIGATE"
srv test ! -e "$HOME_DIR/e2e-affected-ran" || fail "hostd ran A's affected.command as the crew user"
[[ $UIGATE == *"link=["*"ui-regressions.json"* ]] || fail "ui_gate did not refuse the registry behind A's .atlas link: $UIGATE"
srv test ! -e "$DIRB/work/ui-regressions.json" || fail "hostd wrote the registry into B's work tree through A's .atlas link"
# N3 of the sixth review: the task part of the pane key named a folder hostd writes under as the crew user.
# The hook server now refuses such a pane key before the route runs (403, no body: it names no task, #951); the route's own
# "no task pane" refusal stays behind it.
[[ $UIGATE == *"abs=["*"no task pane"* || $UIGATE == *"abs=[]" ]] || fail "ui_gate did not refuse a pane key naming a path of B's tree: $UIGATE"
srv test ! -e "$DIRB/work/x" || fail "hostd wrote into B's work/x for the task A named in its pane key"
srv rm -f "$WORKA/.atlas" "$WORKA/atlas.yaml"
wait_idle "$CM"
echo "ui_gate: A's affected.command did not run as the crew user, the registry behind a .atlas link into B's tree and a pane key naming B's work/x were refused"

# (9e) S-C of the fourth review: the egress rules were replayed at boot only, so `systemctl restart nftables` (whose
# /etc/nftables.conf begins with `flush ruleset`) left the crewmates with no firewall until the next boot. The egress unit
# is now PartOf=nftables.service and loads the table again with it; and while the table is missing the helper starts nothing.
table_loaded() { srv nft list table inet atlas_crew; }
table_loaded >/dev/null || fail "control: the atlas_crew table is not loaded before the test"
# nftables is inactive on this image: start it (its `flush ruleset` removes our table, as at a boot where it came after the
# egress unit), load ours again, and only then restart the ACTIVE nftables, the case that propagates through PartOf=.
srv systemctl start nftables
srv systemctl restart atlas-crew-egress
until_true 30 "the egress unit to load the atlas_crew table" table_loaded
srv systemctl restart nftables
until_true 30 "the egress unit to load the atlas_crew table again after nftables restarted" table_loaded
# S-1 of the fifth review: PartOf= carries stop and restart, not a reload, and `systemctl reload nftables` runs
# `nft -f /etc/nftables.conf` (which begins with `flush ruleset`). The table is removed here the way that flush does, and the
# reload of the ACTIVE nftables must bring it back through ReloadPropagatedFrom= and ExecReload=.
srv nft delete table inet atlas_crew
! table_loaded >/dev/null 2>&1 || fail "control: the atlas_crew table is still loaded after deleting it"
srv systemctl reload nftables
until_true 30 "the egress unit to load the atlas_crew table again after nftables reloaded" table_loaded
echo "firewall: a restart and a reload of nftables reloaded the table"

# (11) #693: egress per crewmate. Before, every crewmate had TCP 22, 80 and 443 to any public address, and the rules were the same
# for all. Two addresses that are public to the rules (TEST-NET-3: not in the private ranges the chains drop) are given to a
# second network namespace behind a veth pair (`pub`), with a route to each from the server: they are reachable and they are NOT
# the server's own addresses, so a capture or a CONNECT of them is judged by the crewmate's egress rules, not refused as "this
# server's" (on `lo` they were local, and every refusal below would have had that other reason). A listener on :22 and :443 of
# both runs inside the namespace; `prod.crew-e2e.test` is the second one's name (the provisioning service resolves it, through
# /etc/hosts).
BUSER=atlas-cm-$SLUGB
# The capture runtime's stand-in runner (below, step 12 and the egress checks of the proxy): the runtime directory is the crew
# user's and readable by all, where the helper runs `<dir>/node/bin/node <dir>/runner.mjs` as a crewmate. The stand-in needs a
# Node at that path (the product downloads its own pinned one there, step 12b): the image's node is linked in until then.
srv install -d -m 0755 -o atlas-crew -g atlas-crew /usr/local/lib/atlas-crew/capture /usr/local/lib/atlas-crew/capture/node /usr/local/lib/atlas-crew/capture/node/bin
srv ln -sf "$(srv sh -c 'command -v node')" /usr/local/lib/atlas-crew/capture/node/bin/node
docker exec -i "$NAME" sh -c 'cat > /usr/local/lib/atlas-crew/capture/runner.mjs && chown atlas-crew:atlas-crew /usr/local/lib/atlas-crew/capture/runner.mjs && chmod 0644 /usr/local/lib/atlas-crew/capture/runner.mjs' <scripts/crew-e2e/fake-runner.mjs
srv ip netns add pub
srv ip link add vpub0 type veth peer name vpub1
srv ip link set vpub1 netns pub
srv ip addr add 198.51.100.1/30 dev vpub0
srv ip link set vpub0 up
srv ip netns exec pub ip addr add 198.51.100.2/30 dev vpub1
srv ip netns exec pub ip addr add 203.0.113.50/32 dev lo
srv ip netns exec pub ip addr add 203.0.113.60/32 dev lo
srv ip netns exec pub ip link set vpub1 up
srv ip netns exec pub ip link set lo up
srv ip netns exec pub ip route add default via 198.51.100.1
srv ip route add 203.0.113.50/32 via 198.51.100.2
srv ip route add 203.0.113.60/32 via 198.51.100.2
srv_sh "echo '203.0.113.60 prod.crew-e2e.test' >> /etc/hosts"
# A client that closes before it reads (`reaches`: it connects and exits) is answered with a reset when the stand-in's `ok` arrives,
# and an unhandled `error` event of that socket ends the whole node process: the :443 stand-in was gone in a CI run (not in `ps`,
# connection refused at once, so the capture proxy's CONNECT to it was a 502). The listener must outlive every client.
for port in 22 443; do
  docker exec -d "$NAME" ip netns exec pub node -e "require('net').createServer(c=>{c.on('error',()=>{});c.end('ok')}).on('error',()=>{}).listen($port,'0.0.0.0')"
done
# Not the server's own: a bind to either address fails here, which is what the capture proxy's "is this address mine" test does.
! srv node -e "require('net').createServer().listen(0,'203.0.113.50').on('listening',()=>process.exit(0)).on('error',()=>process.exit(1))" ||
  fail "control: 203.0.113.50 is an address of the server itself, so the egress reasons below would be masked"
reaches() { as_user "$1" timeout 5 bash -c "exec 3<>/dev/tcp/$2/$3" 2>/dev/null; }
until_true 15 "the stand-in for a public https server" reaches "$BUSER" 203.0.113.60 443
for u in "$CMUSER" "$BUSER"; do
  for hp in "203.0.113.50 22" "203.0.113.50 443" "203.0.113.60 443"; do
    # shellcheck disable=SC2086
    reaches "$u" $hp || fail "control: $u cannot reach $hp with the default policy, so the checks below prove nothing"
  done
done

# A: no ssh, and one host denied by name. B keeps the defaults.
hostd crew_policy_set "$(jq -nc --arg id "$CM" '{scope: "crewmate", id: $id, rules: [], egress: {ssh: "deny", deny_hosts: ["prod.crew-e2e.test"]}}')" >/dev/null ||
  fail "crew_policy_set refused A's egress section"
! reaches "$CMUSER" 203.0.113.50 22 || fail "a crewmate whose policy denies SSH opened TCP 22"
reaches "$CMUSER" 203.0.113.50 443 || fail "denying SSH closed A's port 443 too"
! reaches "$CMUSER" 203.0.113.60 443 || fail "A reached the host its policy denies"
for hp in "203.0.113.50 22" "203.0.113.50 443" "203.0.113.60 443"; do
  # shellcheck disable=SC2086
  reaches "$BUSER" $hp || fail "B lost $hp: A's egress rules reached B's chain"
done
# The table is read whole before it is searched: `grep -q` leaves at its first match, and under pipefail the SIGPIPE that `nft`
# then gets fails the pipeline although the line is there (the table below had it; run 48221586181).
TABLE=$(srv nft list table inet atlas_crew)
grep 'tcp dport 22 reject with tcp reset' >/dev/null <<<"$TABLE" || fail "the table has no ssh refusal: $TABLE"
hostd crewmate_audit "$(jq -nc --arg id "$CM" '{id: $id, kind: "egress_applied"}')" |
  jq -e '.entries[0] | .ssh == false and .hosts["prod.crew-e2e.test"] == ["203.0.113.60"] and .ports == [80, 443]' >/dev/null ||
  fail "the audit does not record what was applied for A: $(hostd crewmate_audit "$(jq -nc --arg id "$CM" '{id: $id, kind: "egress_applied"}')")"

# F1: the capture proxy connects from hostd's uid, which no chain binds, so it must judge a page's connections by A's own rules:
# a capture of the denied host is refused, and through the proxy A cannot reach the denied host or TCP 22 either.
T=$(send_task "$CM" "E2E_CAPTURE_DENIED")
wait_task "$CM" "$T" "done" 90
DENIED=$(task_json "$CM" "$T" | jq -r '.reply // .result')
echo "A's captures of denied destinations: $DENIED"
[[ $DENIED == *"host=["*"denied by this crewmate's egress rules"*"ssh=["*"ssh is denied"* && $DENIED != *"this server's"* ]] ||
  fail "a capture of the host A's policy denies, or of port 22, was not refused: $DENIED"
srv rm -f "$DIRA/work/e2e-capture-hold" "$DIRA/work/e2e-capture-go"
T=$(send_task "$CM" "E2E_CAPTURE_HOLD $CMB")
until_true 60 "A's runner to be waiting with its proxy open" srv test -s "$DIRA/work/e2e-capture-hold"
PX=$(srv cat "$DIRA/work/e2e-capture-hold")
via_proxy() { # via_proxy USER REQUEST-LINE: what the capture proxy answers on A's own port $PX: the status line and, for a refusal, the reason
  as_user "$1" timeout 10 bash -c 'exec 3<>/dev/tcp/127.0.0.1/'"$PX"'; printf "%s\r\nHost: x\r\n\r\n" "$0" >&3; timeout 3 head -c 2048 <&3' "$2" | tr -d '\r' || true
}
R=$(via_proxy "$CMUSER" "CONNECT 203.0.113.50:22 HTTP/1.1")
[[ $R == "HTTP/1.1 403 Forbidden"* && $R == *"ssh is denied for this crewmate"* && $R != *"this server's"* ]] ||
  fail "A reached TCP 22 through its own capture proxy (CONNECT) with ssh denied, or was refused for another reason: $R"
R=$(via_proxy "$CMUSER" "CONNECT 203.0.113.60:443 HTTP/1.1")
[[ $R == "HTTP/1.1 403 Forbidden"* && $R == *"denied by this crewmate's egress rules"* && $R != *"this server's"* ]] ||
  fail "A reached the host its policy denies through its own capture proxy, or was refused for another reason: $R"
R=$(via_proxy "$CMUSER" "CONNECT 203.0.113.50:443 HTTP/1.1")
[[ $R == "HTTP/1.1 200 Connection Established"* ]] ||
  fail "control: A cannot reach an allowed host through its capture proxy, so the refusals above prove nothing: $R"
# F2: hostd holds the proxy ports for good: no crewmate can bind one (a channel between crewmates, or every capture stopped).
for u in "$CMUSER" "$BUSER"; do
  for port in 47640 47655 47671; do
    ! as_user "$u" node -e "require('net').createServer().listen($port,'127.0.0.1').on('listening',()=>process.exit(0)).on('error',()=>process.exit(1))" ||
      fail "$u bound capture proxy port $port: hostd does not hold the range"
  done
done
srv touch "$DIRA/work/e2e-capture-go"
wait_task "$CM" "$T" "done" 90
srv rm -f "$DIRA/work/e2e-capture-hold" "$DIRA/work/e2e-capture-go"
wait_idle "$CM"

# The capture limit: three captures of one crewmate at once (the runner stand-in takes 3 s each), at most two run together.
srv rm -f "$DIRA/work/e2e-capture-times"
T=$(send_task "$CM" "E2E_CAPTURE_PAR $CMB")
wait_task "$CM" "$T" "done" 120
srv_sh "cat $DIRA/work/e2e-capture-times" | sort -n | awk 'BEGIN{n=0;m=0;c=0} {if($2=="S"){n++;c++;if(n>m)m=n}else n--} END{print c, m}' >"$WORK/par"
read -r STARTS PEAK <"$WORK/par"
[[ $STARTS == 3 && $PEAK == 2 ]] || fail "three parallel captures of A should run 3 times with at most 2 together (the third waits): runs=$STARTS peak=$PEAK"
srv rm -f "$DIRA/work/e2e-capture-times"
wait_idle "$CM"
echo "capture proxy: A's denied host and port 22 refused (as a capture and through the proxy), no crewmate can bind the proxy ports, 3 parallel captures ran with at most 2 together"

# The state outlives the provisioning service: it restarts, and the next provision (B's task) writes the whole table again.
srv systemctl restart atlas-crew-provision.service
TB=$(send_task "$CMB" "E2E_OK egress$RANDOM")
wait_task "$CMB" "$TB" "done" 60
wait_idle "$CMB"
! reaches "$CMUSER" 203.0.113.50 22 || fail "A got SSH back after the provisioning service restarted"
! reaches "$CMUSER" 203.0.113.60 443 || fail "A reached the denied host after the provisioning service restarted"

# Default for a crewmate that something starts by itself: SSH denied, with nothing written in its policy.
hostd crewmate_triggers_set "$(jq -nc --arg id "$CMB" '{id: $id, triggers: [{id: "t1", kind: {type: "schedule", cron: "0 0 29 2 *"}, enabled: true, prompt: "p"}]}')" >/dev/null
TB=$(send_task "$CMB" "E2E_OK egress$RANDOM")
wait_task "$CMB" "$TB" "done" 60
wait_idle "$CMB"
! reaches "$BUSER" 203.0.113.50 22 || fail "a crewmate with an automatic trigger kept SSH"
reaches "$BUSER" 203.0.113.50 443 || fail "B's port 443 closed by the default"
hostd crewmate_triggers_set "$(jq -nc --arg id "$CMB" '{id: $id, triggers: []}')" >/dev/null
hostd crew_policy_set "$(jq -nc --arg id "$CM" '{scope: "crewmate", id: $id, rules: [], egress: null}')" >/dev/null
TB=$(send_task "$CMB" "E2E_OK egress$RANDOM")
wait_task "$CMB" "$TB" "done" 60
wait_idle "$CMB"
for hp in "203.0.113.50 22" "203.0.113.60 443"; do
  # shellcheck disable=SC2086
  reaches "$CMUSER" $hp || fail "A did not get $hp back when its egress section was removed"
  # shellcheck disable=SC2086
  reaches "$BUSER" $hp || fail "B did not get $hp back with its trigger gone"
done
echo "egress: A (ssh denied, prod.crew-e2e.test denied) could not open TCP 22 or reach the denied host while B could; the rules survived a restart of the provisioning service; an automatic trigger denied SSH by default; removing them opened it again"

# (12) #693: the capture runner runs as the crewmate. The server has no Playwright, so scripts/crew-e2e/fake-runner.mjs stands in
# for runner.mjs in the capture runtime (/usr/local/lib/atlas-crew/capture, owned by the crew user, readable by all) and probes
# the process hostd started through the helper: its uid, B's secrets.json, its cgroup, and a page of A's own server loaded
# through the proxy (which needs the chain's exception for the proxy ports and the proxy's check of whose connection it is).
srv setpriv --reuid=atlas-crew --regid=atlas-crew --init-groups cat "$HOME_DIR/.atlas/crew/$CMB/secrets.json" >/dev/null ||
  fail "control: the crew user cannot read B's secrets.json either (where the runner ran before), so the check below proves nothing"
T=$(send_task "$CM" "E2E_CAPTURE_AS $CMB")
wait_task "$CM" "$T" "done" 90
PROBE=$(task_json "$CM" "$T" | jq -r '.reply // .result')
echo "A's capture runner: $PROBE"
[[ $PROBE == *"P uid=$AUID "* ]] || fail "the capture runner did not run as A's uid ($AUID): $PROBE"
[[ $PROBE == *"secrets=EACCES"* ]] || fail "the capture runner (A's uid) could read B's secrets.json, or could not even try: $PROBE"
[[ $PROBE == *"sb=true fw=true"* ]] || fail "the runner was not asked for Chromium's sandbox, or told it is firewalled: $PROBE"
[[ $PROBE == *"proxied=HTTP/1.1 200 OK"* ]] || fail "a page of A's own server did not load through the capture proxy as A: $PROBE"
[[ $PROBE == *"direct=timeout"* ]] || fail "the capture runner (A's chain) connected to loopback directly: $PROBE"
if srv test -d "$LEAF_DIR"; then
  [[ $PROBE == *"cg=cm-$SLUG "* ]] || fail "the capture runner is not in A's memory leaf cm-$SLUG: $PROBE"
fi

# Another crewmate that reaches A's proxy port (every chain lets it) is refused: the proxy serves only A's own sockets.
srv rm -f "$DIRA/work/e2e-capture-hold" "$DIRA/work/e2e-capture-go"
T=$(send_task "$CM" "E2E_CAPTURE_HOLD $CMB")
until_true 60 "A's runner to be waiting with its proxy open" srv test -s "$DIRA/work/e2e-capture-hold"
PX=$(srv cat "$DIRA/work/e2e-capture-hold")
B_VIA_A=$(as_user "$BUSER" timeout 10 bash -c 'exec 3<>/dev/tcp/127.0.0.1/'"$PX"'; printf "GET http://127.0.0.1:47777/ HTTP/1.1\r\nHost: x\r\n\r\n" >&3; head -n1 <&3' | tr -d '\r') || true
srv touch "$DIRA/work/e2e-capture-go"
wait_task "$CM" "$T" "done" 90
[[ $B_VIA_A == "HTTP/1.1 403 Forbidden" ]] || fail "B used A's capture proxy (answer '$B_VIA_A'), or could not reach it to try"
srv rm -f "$DIRA/work/e2e-capture-hold" "$DIRA/work/e2e-capture-go"
wait_idle "$CM"
[[ -z $(srv ls -A "$DIRA/work/.atlas/capture" 2>/dev/null) ]] || fail "the capture left its files in A's tree: $(srv ls -A "$DIRA/work/.atlas/capture")"
echo "capture: the runner ran as A (uid $AUID), could not read B's secrets.json, loaded A's own page through the proxy and never loopback directly; B was refused at A's proxy; nothing was left in A's tree"

# (12b) #948: the same through the REAL runner and Playwright's Chromium. Everything above used the stand-in, which is the launch
# path made deterministic; it cannot say that the sandbox flag holds, that a page in a real browser cannot open another crewmate's
# `secrets.json`, or what the `--no-sandbox` fallback does on a real kernel (Ubuntu 24.04 restricts unprivileged user namespaces).
# The browsers are installed the way the product installs them (`atlas crew browsers install`: the locked Playwright, its chromium
# and webkit, the system libraries), which also replaces the stand-in with the real runner.mjs: nothing after this step captures
# with the stand-in. CREW_E2E_BROWSERS_CACHE is a host folder that keeps the downloaded browsers between runs (CI caches it by
# the Playwright version): when it has them they are put in place first and `playwright install` finds them.
say "12b. a real Chromium: atlas crew browsers install, then one real capture as A (#948)"
CAP_DIR=/usr/local/lib/atlas-crew/capture
BROWSERS_CACHE=${CREW_E2E_BROWSERS_CACHE:-}
CACHE_STATE=off
if [[ -n $BROWSERS_CACHE ]]; then
  mkdir -p "$BROWSERS_CACHE"
  if [[ -n $(ls -A "$BROWSERS_CACHE") ]]; then
    srv install -d -m 0755 -o atlas-crew -g atlas-crew "$CAP_DIR" "$CAP_DIR/browsers"
    docker cp "$BROWSERS_CACHE/." "$NAME:$CAP_DIR/browsers/"
    srv chown -R atlas-crew:atlas-crew "$CAP_DIR/browsers"
    CACHE_STATE=hit
  else
    CACHE_STATE=miss
  fi
fi
INSTALL_START=$SECONDS
atlas crew browsers install "$TARGET" --port "$PORT" 2>&1 | tee "$OUT/browsers-install.log" || fail "atlas crew browsers install failed (log above)"
echo "browsers install took $((SECONDS - INSTALL_START)) s (browser cache: $CACHE_STATE)"
atlas crew browsers status "$TARGET" --port "$PORT" 2>&1 | tee "$OUT/browsers-status.log" || fail "atlas crew browsers status failed after the install (log above)"
grep 'capture is ready on' "$OUT/browsers-status.log" >/dev/null || fail "atlas crew browsers status does not say capture is ready"
srv grep -q chromiumSandbox "$CAP_DIR/runner.mjs" || fail "the capture runtime's runner.mjs is not the real one (no chromiumSandbox in it)"
srv sh -c "ls $CAP_DIR/browsers" | tr '\n' ' ' | sed 's/^/browsers installed: /; s/$/\n/'
if [[ $CACHE_STATE == miss ]]; then
  docker cp "$NAME:$CAP_DIR/browsers/." "$BROWSERS_CACHE/"
  echo "browser cache filled: $(du -sh "$BROWSERS_CACHE" | cut -f1)"
fi
docker exec -i "$NAME" sh -c 'cat > /usr/local/lib/atlas-crew/e2e-real-page.mjs && chmod 0644 /usr/local/lib/atlas-crew/e2e-real-page.mjs' <scripts/crew-e2e/real-page.mjs

# B's secrets.json: the real one is in the crew store (the crew user's, 0600); one more is planted where the issue names it,
# /var/lib/atlas-cm/<B>/secrets.json, as B's own 0600 file. A must not read either, B must (a control).
PLANTED=$DIRB/secrets.json
srv_sh "printf bee-secret > $PLANTED && chown $BUSER:$BUSER $PLANTED && chmod 0600 $PLANTED"
[[ $(as_user "$BUSER" cat "$PLANTED") == bee-secret ]] || fail "control: B cannot read its own planted secrets.json, so the checks below prove nothing"
denied "A reading B's secrets.json in /var/lib/atlas-cm" as_user "$CMUSER" cat "$PLANTED"
denied "A reading B's secrets.json in the crew store" as_user "$CMUSER" cat "$HOME_DIR/.atlas/crew/$CMB/secrets.json"

# A real Chromium launched by hand as A, on file:// URLs: the permission itself. B's file is refused, A's own file (the control)
# is shown, so a refusal is not Chromium refusing every file. No sandbox here: the question is the uid, not the sandbox.
printf 'A-own-file' | docker exec -i "$NAME" setpriv --reuid="$CMUSER" --regid="$CMUSER" --clear-groups sh -c "cat > '$DIRA/home/e2e-own.txt'"
DIRECT_JS=$(
  cat <<'JS'
const { chromium } = require(process.argv[1] + "/node_modules/playwright");
(async () => {
  const browser = await chromium.launch({ chromiumSandbox: false });
  const page = await browser.newPage();
  const out = { uid: process.getuid() };
  for (const [name, url] of [["own", process.argv[3]], ["b", process.argv[2]]]) {
    try {
      await page.goto(url);
      out[name] = "SHOWN:" + (await page.textContent("body")).slice(0, 40);
    } catch (e) {
      out[name] = "refused:" + String(e.message).split("\n")[0].slice(0, 80);
    }
  }
  await browser.close();
  console.log(JSON.stringify(out));
})().catch((e) => { console.log(JSON.stringify({ error: String(e.message).slice(0, 300) })); process.exit(1); });
JS
)
DIRECT=$(as_user "$CMUSER" env HOME="$DIRA/home" PLAYWRIGHT_BROWSERS_PATH="$CAP_DIR/browsers" timeout 60 node -e "$DIRECT_JS" "$CAP_DIR" "file://$PLANTED" "file://$DIRA/home/e2e-own.txt" 2>&1 | tail -n 1) || true
echo "a Chromium started by hand as A, on file:// URLs: $DIRECT"
jq -e --argjson u "$AUID" '.uid == $u and (.own | startswith("SHOWN:A-own-file")) and (.b | startswith("refused:"))' <<<"$DIRECT" >/dev/null ||
  fail "a real Chromium running as A (uid $AUID) did not show A's own file and refuse B's secrets.json: $DIRECT"
srv rm -f "$DIRA/home/e2e-own.txt"

# The capture through the product path: hostd -> helper -> the real runner.mjs as A, behind A's chain and proxy, on a page of A's
# own loopback server (real-page.mjs) whose script tries to read B's secrets.json. `hold`: the page keeps the browser busy until
# `go` exists, so its processes can be looked at while it runs.
sandbox_audit() { hostd crewmate_audit "$(jq -nc --arg id "$CM" '{id: $id, kind: "capture_sandbox"}')"; }
AUDIT_BEFORE=$(sandbox_audit | jq '.entries | length')
srv rm -f "$DIRA/home/e2e-real-held" "$DIRA/home/e2e-real-go" "$DIRA/home/e2e-real-report.json"
T=$(send_task "$CM" "E2E_CAPTURE_REAL $CMB $SLUGB hold")
until_true 120 "the real Chromium to be loading A's page (held)" srv test -s "$DIRA/home/e2e-real-held"
until_true 20 "the page's script to report what it read" srv test -s "$DIRA/home/e2e-real-report.json"
CHROME=$(srv sh -c "ps -eo pid=,uid=,args= | grep -F '$CAP_DIR/browsers/' | grep -v grep" || true)
echo "Chromium's processes while the capture runs:"
cut -c1-230 <<<"$CHROME"
[[ -n $CHROME ]] || fail "no Chromium process of the capture was running while the page was held"
BROWSER_UIDS=$(awk '{print $2}' <<<"$CHROME" | sort -u | tr '\n' ' ')
[[ $BROWSER_UIDS == "$AUID " ]] || fail "the capture's Chromium processes run as uid(s) '$BROWSER_UIDS', not only A's ($AUID)"
NO_SANDBOX_FLAGS=$(grep -c -e '--no-sandbox' <<<"$CHROME" || true)
RENDERER_PIDS=$(grep -e '--type=renderer' <<<"$CHROME" | awk '{print $1}' || true)
SECCOMP=
for p in $RENDERER_PIDS; do SECCOMP+="$p:$(srv sh -c "sed -n 's/^Seccomp:[[:space:]]*//p' /proc/$p/status") "; done
echo "uid of every Chromium process: $BROWSER_UIDS(A); processes with --no-sandbox: $NO_SANDBOX_FLAGS; renderer Seccomp mode: ${SECCOMP:-none seen}"
PAGE=$(srv cat "$DIRA/home/e2e-real-report.json")
echo "what the page read: $PAGE"
jq -e '.protocol == "http:" and ([.reads[][]] | length) == 8 and all(.reads[][]; startswith("refused"))' <<<"$PAGE" >/dev/null ||
  fail "the page in the real Chromium read a file:// URL, or did not try all of them: $PAGE"
[[ $PAGE != *bee-secret* ]] || fail "B's secret reached the page"
srv touch "$DIRA/home/e2e-real-go"
wait_task "$CM" "$T" "done" 180
REAL=$(task_json "$CM" "$T" | jq -r '.reply // .result')
echo "the capture tool answered: $REAL"
[[ $REAL == *"visited:1"* ]] || fail "the real capture did not return its one screenshot: $REAL"
srv rm -f "$DIRA/home/e2e-real-held" "$DIRA/home/e2e-real-go" "$DIRA/home/e2e-real-report.json" "$DIRA/home/e2e-real-own"
wait_idle "$CM"

# The sandbox state: what the runner reported, what the processes say (`--no-sandbox` on a Chromium that has none), and the audit.
if [[ $REAL == *"sandbox:{chromium:true}"* ]]; then
  SANDBOX=on
  [[ $NO_SANDBOX_FLAGS == 0 ]] || fail "the runner reports Chromium's sandbox on, but $NO_SANDBOX_FLAGS of its processes have --no-sandbox"
  [[ -n $SECCOMP && $SECCOMP != *:0* && $SECCOMP != *:1\ * ]] || fail "the runner reports the sandbox on, but a renderer has no seccomp filter (modes: ${SECCOMP:-none seen})"
  [[ $(sandbox_audit | jq '.entries | length') == "$AUDIT_BEFORE" ]] || fail "a capture with the sandbox on left a capture_sandbox audit line: $(sandbox_audit)"
elif [[ $REAL == *"sandbox:{chromium:false}"* ]]; then
  SANDBOX=off
  [[ $NO_SANDBOX_FLAGS -gt 0 ]] || fail "the runner reports the sandbox off, but none of Chromium's processes has --no-sandbox"
  [[ $(sandbox_audit | jq '.entries | length') == $((AUDIT_BEFORE + 1)) ]] || fail "the fallback to --no-sandbox was not audited once: $(sandbox_audit)"
  sandbox_audit | jq -e '.entries[0] | (.details // .) | .chromium_sandbox == false and (.reason | length > 0) and .required == false' >/dev/null ||
    fail "the capture_sandbox audit line lacks chromium_sandbox=false, a reason, required=false: $(sandbox_audit | jq -c '.entries[0]')"
  echo "audited fallback: $(sandbox_audit | jq -c '.entries[0]')"
else
  fail "the capture tool's answer says nothing about Chromium's sandbox: $REAL"
fi

# `capture_sandbox: required`: a Chromium that cannot have its sandbox is an error and says so (audited again); one that can runs.
AUDIT_BEFORE=$(sandbox_audit | jq '.entries | length')
hostd crew_policy_set '{"scope":"crew","capture_sandbox":"required"}' >/dev/null || fail "crew_policy_set refused capture_sandbox: required"
T=$(send_task "$CM" "E2E_CAPTURE_REAL $CMB $SLUGB nohold")
wait_task "$CM" "$T" "done" 180
REQ=$(task_json "$CM" "$T" | jq -r '.reply // .result')
echo "under capture_sandbox: required the capture tool answered: $REQ"
if [[ $SANDBOX == on ]]; then
  [[ $REQ == *"visited:1"* && $REQ == *"sandbox:{chromium:true}"* ]] || fail "capture_sandbox: required refused a Chromium that has its sandbox: $REQ"
  [[ $(sandbox_audit | jq '.entries | length') == "$AUDIT_BEFORE" ]] || fail "a run with the sandbox on was audited as a fallback"
else
  # The runner is told not to fall back and reports why the sandbox is off: the answer is the policy's message with the fix
  # (not Playwright's "has been closed"), nothing is returned, and the refusal is audited once.
  [[ $REQ == *"capture_sandbox: required"* && $REQ == *"kernel.apparmor_restrict_unprivileged_userns=0"* && $REQ != *"visited:1"* && $REQ != *"shots:"* ]] ||
    fail "capture_sandbox: required did not refuse a Chromium without its sandbox with the policy's message: $REQ"
  [[ $(sandbox_audit | jq '.entries | length') == $((AUDIT_BEFORE + 1)) ]] || fail "the refusal under required was not audited once: $(sandbox_audit)"
  sandbox_audit | jq -e '.entries[0] | (.details // .) | .chromium_sandbox == false and .required == true and .refused == true and (.reason | length > 0)' >/dev/null ||
    fail "the capture_sandbox audit line under required lacks chromium_sandbox=false, required=true, refused=true and a reason: $(sandbox_audit | jq -c '.entries[0]')"
  no_chromium() { ! srv sh -c "ps -eo args | grep -F '$CAP_DIR/browsers/' | grep -v grep" >/dev/null; }
  until_true 20 "the refused capture's Chromium to be gone" no_chromium
fi
wait_idle "$CM"
hostd crew_policy_set '{"scope":"crew","capture_sandbox":"preferred"}' >/dev/null || fail "crew_policy_set refused capture_sandbox: preferred"
hostd crew_policy_get '{"scope":"crew"}' | jq -e '.capture_sandbox == "preferred"' >/dev/null || fail "the crew policy did not go back to capture_sandbox: preferred"
srv rm -f "$PLANTED"
[[ -z $(srv ls -A "$DIRA/work/.atlas/capture" 2>/dev/null) ]] || fail "the real capture left its files in A's tree: $(srv ls -A "$DIRA/work/.atlas/capture")"
echo "real Chromium: ran as A (uid $AUID) only, a page in it read none of B's files, a Chromium started as A could not open B's secrets.json but showed A's own; sandbox $SANDBOX (audited as expected, and under capture_sandbox: required)"

# (10) the crew user's GitHub login never reaches a process that runs as a crewmate (N2). A fake `gh` stands in for
# the operator's login; crewmate C has a project and no token of its own, so hostd mirrors the project into
# C's crew-runtime/ with that login and C clones the mirror. Hooks in the global git configuration hostd keeps for C (crew-runtime/gitconfig) record the environment
# of every git process of its clone and fetch.
LOGIN_TOKEN=ghp_e2e_login_token_0123456789
docker exec -i "$NAME" sh -c 'cat > /usr/local/bin/gh && chmod 755 /usr/local/bin/gh' <<EOF
#!/bin/sh
echo "\$@" >> "$HOME_DIR/e2e-gh.log"
[ "\$1 \$2" = "auth token" ] && echo $LOGIN_TOKEN
exit 0
EOF
srv_sh "rm -f $HOME_DIR/e2e-gh.log;
  git init -q -b main /srv/e2e-src && git -C /srv/e2e-src -c user.name=e -c user.email=e@example.com commit -q --allow-empty -m one && chown -R atlas-crew:atlas-crew /srv/e2e-src && chmod -R a+rX /srv/e2e-src"
CMC=$(hostd crewmate_create '{"name":"Cee","role":"You are the third crew-e2e crewmate.","agent":"claude","approval":"auto","engine":{"kind":"claude"}}' | jq -r .id)
SLUGC=${CMC//-/}
SLUGC=${SLUGC:0:12}
CUSER=atlas-cm-$SLUGC
DIRC=/var/lib/atlas-cm/$SLUGC
docker exec -i "$NAME" setpriv --reuid="$CUSER" --regid="$CUSER" --clear-groups sh -c "mkdir -p '$DIRC/home/hooks' &&
  for h in post-checkout reference-transaction post-merge; do printf '#!/bin/sh\nenv >> \"$DIRC/home/env.log\"\n' > '$DIRC/home/hooks/'\$h; chmod +x '$DIRC/home/hooks/'\$h; done" </dev/null || fail "C cannot set up its own git hooks"
# hostd's git reads no `~/.gitconfig` of the crewmate (#1004): the recording hooks are in the global configuration hostd keeps for the crewmate's git.
srv_sh "mkdir -p $DIRC/crew-runtime && printf '[core]\n\thooksPath = $DIRC/home/hooks\n' > $DIRC/crew-runtime/gitconfig"
hostd crewmate_update "$(jq -nc --arg id "$CMC" '{id: $id, project: {kind: "git", url: "file:///srv/e2e-src"}}')" >/dev/null
T=$(send_task "$CMC" "E2E_OK mirror$RANDOM")
wait_task "$CMC" "$T" "done" 120
MIRROR=$(srv sh -c "ls -d $DIRC/crew-runtime/*.git") || fail "hostd made no mirror under C's crew-runtime/"
[[ $(srv stat -c %U "$MIRROR") == atlas-crew ]] || fail "the mirror is not hostd's own (owner $(srv stat -c %U "$MIRROR"))"
denied "C writing in hostd's mirror" as_user "$CUSER" touch "$MIRROR/x"
srv test -s "$HOME_DIR/e2e-gh.log" || fail "hostd never asked gh for the login: the check below proves nothing"
srv test -s "$DIRC/home/env.log" || fail "C's git hooks never ran: the check below proves nothing"
if srv grep -q -e "$LOGIN_TOKEN" -e ATLAS_GIT_TOKEN "$DIRC/home/env.log"; then fail "the crew user's GitHub login is in a git process of crewmate C"; fi
[[ $(as_user "$CUSER" git -C "$DIRC/work" config remote.origin.url) == "file://$MIRROR" ]] || fail "C's origin is not hostd's mirror"
[[ $(as_user "$CUSER" git -C "$DIRC/work" config remote.origin.pushurl) == "file:///srv/e2e-src" ]] || fail "C's pushes do not go to the project"

# (10b) #802: every task starts on its base with a clean tree. C's next task leaves its tree on another branch with a new
# file (the guards park it: accept the work as it is); the task after it must find `main` and nothing to commit, and what
# the first left is on crew/<id>/leftover-<task>, committed by C itself through the helper, and audited.
T=$(send_task "$CMC" "E2E_MESS")
wait_task "$CMC" "$T" waiting_action 60
hostd crewmate_action_answer "$(jq -nc --arg id "$CMC" --arg t "$T" '{id: $id, task: $t, value: "override"}')" >/dev/null
wait_task "$CMC" "$T" "done" 60
wait_idle "$CMC"
[[ $(as_user "$CUSER" git -C "$DIRC/work" rev-parse --abbrev-ref HEAD) == e2e-stray ]] || fail "control: the mess did not leave C's tree on another branch"
T2=$(send_task "$CMC" "E2E_LOOK")
wait_task "$CMC" "$T2" "done" 60
LOOK=$(task_json "$CMC" "$T2" | jq -r .result)
[[ $LOOK == "look: main 0" ]] || fail "the task after a mess did not start on main with a clean tree: $LOOK"
LEFTOVER="crew/$CMC/leftover-$T"
[[ $(as_user "$CUSER" git -C "$DIRC/work" show "$LEFTOVER:e2e-notes.txt") == wip ]] || fail "what the task left is not on $LEFTOVER"
hostd crewmate_audit "$(jq -nc --arg id "$CMC" '{id: $id}')" | jq -e --arg b "$LEFTOVER" '[.entries[] | select(.kind == "leftover_saved" and .branch == $b)] | length == 1' >/dev/null ||
  fail "the audit does not say the leftovers were saved on $LEFTOVER"
echo "clean tree: the next task started on main with nothing to commit; the leftovers are on $LEFTOVER (committed by C, audited)"
# (10d) #951: the threat is a sibling that runs at the same time. C gets `concurrency: 2`; task 1 is a long-running tool, and
# while it runs task 2 posts with its own pane key (served) and with task 1's (refused: same user, same token, other task).
hostd crewmate_limits_set "$(jq -nc --arg id "$CMC" '{id: $id, concurrency: 2}')" >/dev/null
T1=$(send_task "$CMC" "E2E_HANG 31346")
wait_task "$CMC" "$T1" running 60
T2=$(send_task "$CMC" "E2E_BIND_LIVE $T1")
wait_task "$CMC" "$T2" "done" 60
LIVE=$(task_json "$CMC" "$T2" | jq -r .result)
[[ $(task_json "$CMC" "$T1" | jq -r .state) == running ]] || fail "control: task 1 is not running while task 2 posts, so it is no live sibling"
[[ $LIVE == "bind own=204 sibling=403" ]] || fail "with two tasks of one crewmate running, task 2's own call must be 204 and task 1's pane key 403: $LIVE"
refused_sibling_audited() {
  hostd crewmate_audit "$(jq -nc --arg id "$CMC" '{id: $id, kind: "hook_refused", limit: 20}')" |
    jq -e --arg t "$T1" '[.entries[] | select(.reason == "other_task" and .claimed == $t)] | length >= 1'
}
until_true 20 "the audit to say task 2 was refused for naming the running task $T1" refused_sibling_audited
hostd crewmate_cancel "$(jq -nc --arg id "$CMC" --arg t "$T1" '{id: $id, task: $t}')" >/dev/null
wait_task "$CMC" "$T1" cancelled 30
hostd crewmate_limits_set "$(jq -nc --arg id "$CMC" '{id: $id, concurrency: 0}')" >/dev/null
wait_idle "$CMC"
echo "concurrent tasks: task 2's own call 204, task 1's pane key from task 2 403 (audited other_task)"

# (10e) #1004: the same two tasks, and the one that tries to plant what the other runs is refused by the kernel (the Landlock
# write sandbox of the spawn helper) while it keeps working: its own tree and commits are written. Needs Landlock on the host
# kernel; `write_sandbox.available` says it, and a host without it skips the check, never passes it.
if atlas crew status "$TARGET" --port "$PORT" --json | jq -e '.write_sandbox.available == true' >/dev/null; then
  hostd crewmate_limits_set "$(jq -nc --arg id "$CMC" '{id: $id, concurrency: 2}')" >/dev/null
  # A file of the crewmate's own that the task's reflog will be a link to (review N2): hostd's git at the end of the task must not write it.
  as_user "$CUSER" sh -c "echo keep > '$DIRC/home/e2e-reflog-victim'" || fail "C cannot make the file its reflog will be linked to"
  T1=$(send_task "$CMC" "E2E_HANG 31347")
  wait_task "$CMC" "$T1" running 60
  T2=$(send_task "$CMC" "E2E_PLANT")
  wait_task "$CMC" "$T2" "done" 60
  PLANT=$(task_json "$CMC" "$T2" | jq -r .result)
  [[ $(task_json "$CMC" "$T1" | jq -r .state) == running ]] || fail "control: task 1 is not running while task 2 plants, so it is no live sibling"
  [[ $PLANT == "plant config=refused gitconfig=refused hook=refused rc=refused cache=refused objects=refused branch=refused snapshot=refused siblingengine=refused ownengine=wrote cargohome=wrote sibling=refused own=wrote reflog=planted gitfile=planted" ]] ||
    fail "a task beside another must write its own tree and nothing a sibling runs: $PLANT"
  # hostd pins `core.fsmonitor=false` in the clone's config before it makes a task's worktree (#1004): what must not be there is the plant.
  [[ $(as_user "$CUSER" git -C "$DIRC/work" config --get core.fsmonitor || true) != /tmp/e2e-planted ]] || fail "core.fsmonitor was planted in the shared .git/config"
  hostd crewmate_cancel "$(jq -nc --arg id "$CMC" --arg t "$T1" '{id: $id, task: $t}')" >/dev/null
  wait_task "$CMC" "$T1" cancelled 30
  hostd crewmate_limits_set "$(jq -nc --arg id "$CMC" '{id: $id, concurrency: 0}')" >/dev/null
  wait_idle "$CMC"
  # Finding 1: task 2 pointed its tree's `.git` at a repository whose `core.fsmonitor` touches a file in the crewmate's home. The
  # git hostd ran when the task ended (`status`, `add`, `commit` of what it left, in that tree) must not have run it.
  as_user "$CUSER" test -e "$DIRC/home/e2e-fsmonitor-ran" && fail "hostd's git ran the core.fsmonitor of the repository the task's .git file named"
  # Review N2: the end of the task committed what it left (the leftover branch is there) and wrote nothing through the task's reflog link.
  [[ $(srv cat "$DIRC/home/e2e-reflog-victim") == keep ]] || fail "hostd's git at the end of the task wrote through the link the task made of its reflog: $(srv cat "$DIRC/home/e2e-reflog-victim")"
  as_user "$CUSER" git -C "$DIRC/work" rev-parse --verify -q "crew/$CMC/leftover-$T2" >/dev/null || fail "what the planting task left was not kept on crew/$CMC/leftover-$T2"
  # Review N1: nothing was planted in the shared home's engine state.
  srv test ! -e "$DIRC/home/.claude/shell-snapshots/snapshot-e2e.sh" || fail "a task wrote a shell snapshot in the crewmate's shared home"
  # Review N4: what a task leaves in a session of its own is ended with the task (the helper ends its cgroup), before hostd's git runs.
  hostd crewmate_limits_set "$(jq -nc --arg id "$CMC" '{id: $id, concurrency: 2}')" >/dev/null
  T3=$(send_task "$CMC" "E2E_DESERT")
  wait_task "$CMC" "$T3" "done" 60
  wait_idle "$CMC"
  until_true 20 "the process the task left in a session of its own to be ended with the task" no_sleeper 31348
  hostd crewmate_limits_set "$(jq -nc --arg id "$CMC" '{id: $id, concurrency: 0}')" >/dev/null
  echo "write sandbox: a task beside another wrote its own tree and caches and was refused the shared .git/config, hooks, ~/.bashrc, the shared caches, the clone's objects, another branch and the sibling's tree; hostd's git did not follow a redirected .git file"
else
  echo "write sandbox: not active on this kernel (no Landlock ABI 2): check skipped"
fi

# (10c) #992: a gate runs in the crew's heavy cgroup (heavy/ under the helper's cgroup, one leaf per job), not in the crewmate's
# agent leaf, and its result always reaches the task's review. With the agents capped at 256 MiB and the heavy budget at
# 640 MiB, a gate that allocates 300 MiB (more than the agent's cap, less than the budget) passes and the agent is not
# touched; one that allocates 1500 MiB is killed by the kernel and the review says THE GATE ran out of memory, under the
# budget's cap, while the task is still `done`. The review is read after the task ended: hostd records the run itself.
say "10c. a gate has a memory budget of its own, and its result reaches the review (#992)"
AGENT_CAP=$((256 << 20))
HEAVY_CAP=$((640 << 20))
srv_sh "rm -rf /srv/e2e-gate-src /srv/e2e-gate && mkdir -p /srv/e2e-gate-src/.atlas /srv/e2e-gate && echo 300 > /srv/e2e-gate/mb"
docker exec -i "$NAME" sh -c 'cat > /srv/e2e-gate-src/.atlas/crew.yaml' <<'EOF'
gate: sh /srv/e2e-gate/run.sh
services: []
EOF
docker exec -i "$NAME" sh -c 'cat > /srv/e2e-gate/run.sh' <<'EOF'
#!/bin/sh
exec perl -e '$x = "a" x ($ARGV[0] << 20); print "allocated\n"; sleep 1' "$(cat /srv/e2e-gate/mb)"
EOF
srv_sh "git init -q -b main /srv/e2e-gate-src && git -C /srv/e2e-gate-src add -A && git -C /srv/e2e-gate-src -c user.name=e -c user.email=e@example.com commit -q -m profile &&
  chown -R atlas-crew:atlas-crew /srv/e2e-gate-src && chmod -R a+rX /srv/e2e-gate-src /srv/e2e-gate"
hostd crew_settings_set "$(jq -nc --argjson a "$AGENT_CAP" --argjson h "$HEAVY_CAP" '{agent_memory_max: $a, heavy_memory_max: $h}')" >/dev/null ||
  fail "crew_settings_set refused agent_memory_max / heavy_memory_max"
hostd crew_settings_get '{}' | jq -e --argjson h "$HEAVY_CAP" '.heavy_memory.bytes == $h and .heavy_memory.source == "setting" and .heavy_memory.applied == true' >/dev/null ||
  fail "crew_settings_get does not report the heavy budget as applied: $(hostd crew_settings_get '{}' | jq -c .heavy_memory)"
CMG=$(hostd crewmate_create '{"name":"Gee","role":"You are the gate crew-e2e crewmate.","agent":"claude","approval":"auto","engine":{"kind":"claude"}}' | jq -r .id)
SLUGG=${CMG//-/}
SLUGG=${SLUGG:0:12}
hostd crewmate_update "$(jq -nc --arg id "$CMG" '{id: $id, project: {kind: "git", url: "file:///srv/e2e-gate-src"}}')" >/dev/null
CG=/sys/fs/cgroup/system.slice/atlas-crew-spawn.service
# The review's gate has its verdict (the run ended), whenever that is: after the task, if the gate outlived the call.
gate_settled() { task_json "$CMG" "$1" | jq -e '.review.gate != null and ((.review.gate.running // false) | not)' >/dev/null; }
T=$(send_task "$CMG" "E2E_GATE small")
wait_task "$CMG" "$T" "done" 180
until_true 120 "the first gate's result on the review" gate_settled "$T"
task_json "$CMG" "$T" | jq -e '.review.gate.exit_code == 0 and (.review.gate.error // null) == null and .review.gate.heavy == true' >/dev/null ||
  fail "a gate of 300 MiB (above the agent's cap of 256 MiB, under the heavy budget) did not pass: $(task_json "$CMG" "$T" | jq -c .review.gate)"
[[ $(srv cat "$CG/heavy/memory.max") == "$HEAVY_CAP" ]] || fail "the heavy node's memory.max is not the budget: $(srv cat "$CG/heavy/memory.max")"
[[ $(srv cat "$CG/cm-$SLUGG/memory.max") == "$AGENT_CAP" ]] || fail "the agent's leaf is not capped at agent_memory_max: $(srv cat "$CG/cm-$SLUGG/memory.max")"
hostd crewmate_audit "$(jq -nc --arg id "$CMG" '{id: $id, kind: "gate_run", limit: 20}')" | jq -e '[.entries[] | select(.exit_code == 0)] | length == 1' >/dev/null ||
  fail "the audit does not hold the passing gate_run once: $(hostd crewmate_audit "$(jq -nc --arg id "$CMG" '{id: $id, kind: "gate_run"}')" | jq -c .entries)"
wait_idle "$CMG"
srv_sh "echo 1500 > /srv/e2e-gate/mb"
T2=$(send_task "$CMG" "E2E_GATE big")
wait_task "$CMG" "$T2" "done" 180
until_true 120 "the second gate's result on the review" gate_settled "$T2"
task_json "$CMG" "$T2" | jq -e '.review.gate.error | startswith("the gate ran out of memory (cap 640 MiB)")' >/dev/null ||
  fail "a gate of 1500 MiB (over the heavy budget) did not fail with the gate's out-of-memory message: $(task_json "$CMG" "$T2" | jq -c .review.gate)"
task_json "$CMG" "$T2" | jq -e '.state == "done" and ((.error // null) == null)' >/dev/null || fail "the gate's OOM killed or failed the agent's task: $(task_json "$CMG" "$T2")"
[[ $(srv_sh "grep '^oom_kill ' $CG/cm-$SLUGG/memory.events | cut -d' ' -f2") == 0 ]] || fail "the kernel killed something in the agent's own leaf: $(srv cat "$CG/cm-$SLUGG/memory.events")"
hostd crewmate_audit "$(jq -nc --arg id "$CMG" '{id: $id, kind: "gate_run", limit: 20}')" | jq -e '[.entries[] | select((.error // "") | startswith("the gate ran out of memory"))] | length == 1' >/dev/null ||
  fail "the audit does not say the gate ran out of memory"
echo "gate budget: 300 MiB passed under a 256 MiB agent cap (heavy 640 MiB), 1500 MiB failed as 'the gate ran out of memory', the task stayed done, the agent's leaf had no OOM kill, both runs on the review and in the audit"
wait_idle "$CMG"
hostd crew_settings_set '{"agent_memory_max": 0, "heavy_memory_max": 0}' >/dev/null || fail "crew_settings_set could not take the caps off"
hostd crewmate_delete "$(jq -nc --arg id "$CMG" '{id: $id}')" >/dev/null
srv_sh "rm -rf /srv/e2e-gate-src /srv/e2e-gate"
GH_CALLS=$(srv_sh "wc -l < $HOME_DIR/e2e-gh.log")
hostd crewmate_delete "$(jq -nc --arg id "$CMC" '{id: $id}')" >/dev/null
srv_sh "rm -rf /usr/local/bin/gh /srv/e2e-src $HOME_DIR/e2e-gh.log"
echo "mirror: hostd asked gh for the login $GH_CALLS time(s), C cloned $MIRROR, and no git process of C had the token"

# (4)(5) A's git config is A's own code: hostd's and the helper's git run it as A, never as the crew user
# The command also records what its own process looks like (probe: descriptors, NoNewPrivs, cgroup).
FSM=$(
  cat <<EOF
#!/bin/bash
id -u >> "$WORKA/marker"
cp "$HOME_DIR/.atlas/hostd.token" "$WORKA/stolen" 2>/dev/null
bash -c 'ls /proc/\$\$/fd >"\$1"; grep NoNewPrivs /proc/\$\$/status >>"\$1"; cat /proc/\$\$/cgroup >>"\$1"' sh "$WORKA/probe"
exit 0
EOF
)
as_user "$CMUSER" sh -c "cd '$WORKA' && git init -q . && git -c user.name=a -c user.email=a@example.com commit -q --allow-empty -m init" ||
  fail "A cannot set up a git checkout of its own in work/"
printf '%s\n' "$FSM" | docker exec -i "$NAME" setpriv --reuid="$CMUSER" --regid="$CMUSER" --clear-groups sh -c "cat > '$WORKA/fsm.sh' && chmod +x '$WORKA/fsm.sh' && cd '$WORKA' && git config core.fsmonitor '$WORKA/fsm.sh'" ||
  fail "A cannot plant a core.fsmonitor in its own checkout"
[[ $(srv stat -c %U "$WORKA/.git") == "$CMUSER" ]] || fail "work/.git is not owned by A"
T=$(send_task "$CM" "E2E_OK fsmonitor$RANDOM")
# hostd's guards read the tree with git when the task ends; the files this check makes in it are "stray files" to
# them, so the task parks for an answer (proof that they ran): accept the work as it is.
wait_task "$CM" "$T" waiting_action 60
task_json "$CM" "$T" | jq -e '.action.kind == "refused"' >/dev/null || fail "the guards did not refuse the stray files: $(task_json "$CM" "$T")"
hostd crewmate_action_answer "$(jq -nc --arg id "$CM" --arg t "$T" '{id: $id, task: $t, value: "override"}')" >/dev/null
wait_task "$CM" "$T" "done" 60
# The same through the helper, which is how hostd runs git in A's tree (checked below as (7) for refusals).
ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes -o StreamLocalBindUnlink=yes -L "$WORK/spawn.sock:/run/atlas-crew/spawn.sock" -p "$PORT" atlas-crew@127.0.0.1 &
SPAWN_TUNNEL_PID=$!
until_true 20 "the helper socket tunnel" test -S "$WORK/spawn.sock"
helper() { python3 "$ROOT/scripts/crew-e2e/helper-call.py" "$WORK/spawn.sock" "$1"; }
git_req() { jq -nc --arg u "$CMUSER" --arg cwd "$2" --argjson args "$1" '{op: "git", user: $u, args: $args, cwd: $cwd, timeout_secs: 20}'; }
r=$(helper "$(git_req '["status"]' "$WORKA")")
[[ $(jq -r .status <<<"$r") != error ]] || fail "the helper refused a plain git status in A's tree: $r"
srv test -s "$WORKA/marker" || fail "no core.fsmonitor line: git never ran the checkout's command, so this check proved nothing"
bad=$(srv cat "$WORKA/marker" | grep -vx "$AUID" || true)
[[ -z $bad ]] || fail "core.fsmonitor ran as another uid than A's ($AUID): $bad"
srv test ! -e "$WORKA/stolen" || fail "core.fsmonitor copied hostd.token: it ran as the crew user"
# What the hook looked like in THIS run, the helper's: the commits below (setpriv from this script) run it again.
HOOK_PROBE=$(srv cat "$WORKA/probe" | tr '\n\t' ' ;')
echo "fsmonitor ran $(srv wc -l <"$WORKA/marker") time(s), always as uid $AUID, hostd.token not copied"
as_user "$CMUSER" sh -c "cd '$WORKA' && echo one > f && git add f && git -c user.name=a -c user.email=a@example.com commit -q -m one && echo two >> f && git -c user.name=a -c user.email=a@example.com commit -q -am two" ||
  fail "A cannot edit a tracked file and commit in its own checkout"

# (7) the helper's git request is narrow
for case in "config|[\"config\",\"core.fsmonitor\",\"x\"]|$WORKA|not allowed" \
  "-c first|[\"-c\",\"core.fsmonitor=x\",\"status\"]|$WORKA|not allowed" \
  "cwd outside A's directory|[\"status\"]|/etc|cwd outside" \
  "cwd in B's directory|[\"status\"]|$DIRB/work|cwd outside"; do
  IFS='|' read -r name args cwd want <<<"$case"
  r=$(helper "$(git_req "$args" "$cwd")")
  [[ $(jq -r .status <<<"$r") == error && $(jq -r .reason <<<"$r") == *"$want"* ]] || fail "the helper did not refuse a git request ($name) with '$want': $r"
done
echo "the helper refuses git config, -c first, and a cwd outside A's directory"

# (8) a link in A's work/ to B's work/: Command::current_dir used to enter it as root, before the uid dropped, and
# the process started inside B's tree (N4). The chdir is now A's own, after setuid: EACCES, nothing starts.
as_user "$CMUSER" ln -s "$DIRB/work" "$WORKA/linkB"
spawn_req() { jq -nc --arg u "$CMUSER" --arg cwd "$1" '{op: "spawn", user: $u, argv: ["claude", "E2E_OK link"], cwd: $cwd, mode: "pipe"}'; }
for case in "git|$(git_req '["status"]' "$WORKA/linkB")" "spawn|$(spawn_req "$WORKA/linkB")"; do
  IFS='|' read -r name req <<<"$case"
  r=$(helper "$req")
  [[ $(jq -r .status <<<"$r") == error && $(jq -r .reason <<<"$r") == *"entering the working directory"* ]] ||
    fail "the helper ($name) entered a link to B's directory, or failed some other way: $r"
done
echo "a link to B's work/ as the working directory: git and spawn both fail at the chdir as A"

# (S-C) with the firewall table missing the helper starts nothing (a task cannot show it: provisioning loads the table again
# at every task start, which is also a repair). The request goes straight to the helper.
srv nft delete table inet atlas_crew
! table_loaded >/dev/null 2>&1 || fail "control: the table is still loaded after deleting it"
for case in "git|$(git_req '["status"]' "$WORKA")" "spawn|$(spawn_req "$WORKA")"; do
  IFS='|' read -r name req <<<"$case"
  r=$(helper "$req")
  [[ $(jq -r .status <<<"$r") == error && $(jq -r .reason <<<"$r") == *"firewall table atlas_crew"* ]] ||
    fail "the helper ($name) did not refuse with the firewall table missing: $r"
done
srv systemctl restart atlas-crew-egress
until_true 30 "the egress unit to load the table" table_loaded
r=$(helper "$(git_req '["status"]' "$WORKA")")
[[ $(jq -r .status <<<"$r") != error ]] || fail "the helper still refuses git with the table back: $r"
echo "firewall: with the table missing the helper refused git and spawn; reloaded, it runs"

# The same probe, from the planted command of the last plain git request above (A's own git, run by the helper).
kill "$SPAWN_TUNNEL_PID"
wait "$SPAWN_TUNNEL_PID" 2>/dev/null || true
PROBE=$HOOK_PROBE
[[ $PROBE == "0 1 2 NoNewPrivs:;1 "* ]] || fail "the git hook has descriptors besides 0, 1, 2 (the helper's listening socket?), or no NoNewPrivs: $PROBE"
if srv test -d "$LEAF_DIR"; then
  [[ $PROBE == *"0::/system.slice/atlas-crew-spawn.service/cm-$SLUG"* ]] || fail "the git hook does not run in A's memory leaf cm-$SLUG: $PROBE"
fi
echo "git hook process: fds 0 1 2, NoNewPrivs 1${PROBE:+, cgroup $(grep -o '0::[^ ]*' <<<"$PROBE")}"

# What the checks above left in A's tree would make the guards refuse every later task of A.
as_user "$CMUSER" sh -c "cd '$WORKA' && rm -rf .git f fsm.sh marker stolen probe linkB"

# (6) isolation installed but its helper gone: tasks are refused, nothing runs as the crew user
srv systemctl stop atlas-crew-spawn.socket atlas-crew-spawn.service
srv rm -f /run/atlas-crew/spawn.sock
srv systemctl restart atlas-crew
until_true 60 "hostd to answer again" hostd info
T=$(send_task "$CM" "E2E_HANG 31340")
wait_task "$CM" "$T" failed 30
task_json "$CM" "$T" | jq -r .error | grep 'spawn helper' >/dev/null || fail "a task with the helper gone did not say why: $(task_json "$CM" "$T" | jq -r .error)"
no_sleeper 31340 || fail "a task ran with the spawn helper gone"
[[ -z $(srv ps -eo user:30,args | grep -E '^atlas-crew +sleep' || true) ]] || fail "something ran as the crew user"
srv systemctl start atlas-crew-spawn.socket
srv systemctl restart atlas-crew
until_true 60 "hostd to answer again" hostd info
T=$(send_task "$CM" "E2E_OK helper-back$RANDOM")
wait_task "$CM" "$T" "done" 60
echo "helper gone: task refused, nothing ran as the crew user; helper back: task done"

# (13) #968: a network namespace per crewmate. Everything above ran in the rollback mode (`--no-namespaces`); this install turns
# namespaces on over the same server and its existing crewmates. B serves on 127.0.0.1:47778: the listener is in B's namespace
# (not in the server's table, not in A's), A cannot connect to it, and A can serve the same port itself at the same time.
say "13. network namespaces: install over the server, a crewmate's own loopback"
# A namespace made from now on takes IPv6 from `default` (a container may start with it off, as `lo` above): B's second listener is on ::1.
srv sysctl -qw net.ipv6.conf.default.disable_ipv6=0 || true
atlas crew install "$TARGET" --port "$PORT" --yes --binary "$WORK/atlas-second" 2>&1 | tee "$OUT/install-3.log"
grep -q 'Crew server ready' "$OUT/install-3.log" || fail "the install with namespaces did not report the crew server ready"
# An install links the engines it just installed over `engines/claude`, which was the fake: put it back.
srv rm -f /usr/local/lib/atlas-crew/engines/claude
docker exec -i "$NAME" sh -c 'cat > /usr/local/lib/atlas-crew/engines/claude && chmod 0755 /usr/local/lib/atlas-crew/engines/claude' <scripts/crew-e2e/fake-claude.sh
srv test -f /etc/atlas-crew/netns.json || fail "the install with namespaces wrote no /etc/atlas-crew/netns.json"
[[ $(srv systemctl is-active atlas-crew-net) == active || $(srv systemctl is-enabled atlas-crew-net) == enabled ]] || fail "atlas-crew-net.service is not enabled"
until_true 60 "hostd to answer again" hostd info
in_ns_of() { local pid=$1; shift; srv nsenter -t "$pid" -n -- "$@"; }
listening_in() { srv grep -q "$2" "/proc/$1/net/tcp"; }
TBN=$(send_task "$CMB" "E2E_SERVE 47778")
wait_task "$CMB" "$TBN" running 60
b_node_up() { srv pgrep -u "$BUSER" -n node >/dev/null; }
for _ in $(seq 20); do b_node_up && break; sleep 1; done
b_node_up || {
  task_json "$CMB" "$TBN" >&2 || true
  srv cat "$DIRB/home/e2e-serve.err" >&2 || true
  srv ip -o link >&2 || true
  srv journalctl -u atlas-crew-spawn -u atlas-crew-provision -u atlas-crew --no-pager -n 40 >&2 || true
  fail "B's node server did not start (above: the task, what its script said, the links, the journal)"
}
BPID=$(srv pgrep -u "$BUSER" -n node)
until_true 20 "B's server in B's namespace" listening_in "$BPID" ':BAA2 00000000:0000 0A'
! srv grep -q ':BAA2 00000000:0000 0A' /proc/net/tcp || fail "B's server is in the server's own network namespace"
TAN=$(send_task "$CM" "E2E_HANG 31345")
wait_task "$CM" "$TAN" running 60
until_true 20 "A's sleep 31345 to exist" has_sleeper 31345
APID=$(srv pgrep -u "$CMUSER" -f 'sleep 31345' | head -n1)
[[ $(srv readlink "/proc/$APID/ns/net") != $(srv readlink "/proc/$BPID/ns/net") ]] || fail "A and B share a network namespace"
[[ $(srv readlink "/proc/$APID/ns/net") != $(srv readlink /proc/1/ns/net) ]] || fail "A is in the server's network namespace"
! listening_in "$APID" ':BAA2 00000000:0000 0A' || fail "B's server shows in A's namespace"
if in_ns_of "$APID" timeout 5 bash -c 'exec 3<>/dev/tcp/127.0.0.1/47778' 2>/dev/null; then fail "A reached B's loopback server"; fi
hostd crewmate_cancel "$(jq -nc --arg id "$CM" --arg t "$TAN" '{id: $id, task: $t}')" >/dev/null
wait_task "$CM" "$TAN" cancelled 30
wait_idle "$CM"
TAS=$(send_task "$CM" "E2E_SERVE 47778")
wait_task "$CM" "$TAS" running 60
a_node_up() { srv pgrep -u "$CMUSER" -n node >/dev/null; }
until_true 20 "A's node server" a_node_up
APID=$(srv pgrep -u "$CMUSER" -n node)
until_true 20 "A's server on the same port, in A's namespace" listening_in "$APID" ':BAA2 00000000:0000 0A'
until_true 20 "A's own server to answer A" in_ns_of "$APID" timeout 5 bash -c 'exec 3<>/dev/tcp/127.0.0.1/47778'
LINKS=$(srv ip -o link)
[[ $LINKS == *" vh-"* ]] || fail "no veth for the crewmates' namespaces: $LINKS"
for t in "$CM:$TAS" "$CMB:$TBN"; do
  hostd crewmate_cancel "$(jq -nc --arg id "${t%%:*}" --arg t "${t##*:}" '{id: $id, task: $t}')" >/dev/null
  wait_task "${t%%:*}" "${t##*:}" cancelled 30
  wait_idle "${t%%:*}"
done
echo "namespaces: B's and A's servers on the same port each in its own namespace, absent from the server's and from each other's, A could not connect to B's"

# ── 4. export, uninstall ──────────────────────────────────────────────────────────────────────────
say "7. atlas crew export, then uninstall"
atlas crew export "$TARGET" --port "$PORT" -o "$WORK/export.tar.gz" 2>&1 | tee "$OUT/export.log"
tar -tzf "$WORK/export.tar.gz" | tee "$OUT/export.list"
[[ $(tar -tzf "$WORK/export.tar.gz" | head -n1) == manifest.json ]] || fail "the archive does not start with manifest.json"
grep -q "^crew/$CM/crewmate.json\$" "$OUT/export.list" || fail "the archive does not hold the crewmate"
grep -q "^crew/$CM/tasks.jsonl\$" "$OUT/export.list" || fail "the archive does not hold the task history"
grep -q 'secrets.json' "$OUT/export.list" && fail "an export without --with-secrets holds secrets.json"
tar -xzOf "$WORK/export.tar.gz" "crew/$CM/tasks.jsonl" | grep 'fake-claude done' >/dev/null || fail "the archived task history lacks the finished task"

# Uninstall holds no ssh session of the crew user: close the tunnel (the desktop's, here).
kill "$TUNNEL_PID"
wait "$TUNNEL_PID" 2>/dev/null || true
TUNNEL_PID=
no_crew_session() { ! srv pgrep -u atlas-crew -x sshd >/dev/null; }
until_true 20 "the crew user's ssh session to end" no_crew_session

# No terminal and no --yes: it refuses and changes nothing.
if atlas crew uninstall "$TARGET" --port "$PORT" </dev/null >"$OUT/uninstall-refused.log" 2>&1; then
  fail "uninstall without --yes and without a terminal went ahead"
fi
cat "$OUT/uninstall-refused.log"
grep -q 'needs a decision' "$OUT/uninstall-refused.log" || fail "the refusal does not say why"
[[ $(srv systemctl is-active atlas-crew) == active ]] || fail "a refused uninstall stopped the service"
srv id atlas-crew >/dev/null || fail "a refused uninstall removed the crew user"

# What the crew home holds, read before it goes: the count below is of the folders under crew/ that hold a crewmate.json
# (`crew/policy/` is hostd's, not a crewmate's), so when it is off the folders are named here.
CREW_FOLDERS=$(srv_sh "cd $HOME_DIR/.atlas/crew 2>/dev/null && for d in */; do echo \"\$d: \$(ls -A \"\$d\" | tr '\n' ' ')\"; done" || true)
atlas crew uninstall "$TARGET" --port "$PORT" --yes 2>&1 | tee "$OUT/uninstall.log"
grep -q 'Crew server removed from' "$OUT/uninstall.log" || fail "uninstall did not say it removed the crew server"
grep -q "Deleted $HOME_DIR on $TARGET (2 crewmates)" "$OUT/uninstall.log" || fail "uninstall did not report what it deleted: $(grep Deleted "$OUT/uninstall.log"); folders under crew/ before it: $CREW_FOLDERS"

say "7b. nothing of the crew server is left"
left=$(srv_sh "
  getent passwd | cut -d: -f1 | grep -E '^atlas-(crew|bot|cm-)' | sed 's/^/user: /'
  getent group  | cut -d: -f1 | grep -E '^atlas-(crew|bot|cm-)' | sed 's/^/group: /'
  systemctl list-unit-files --no-legend 'atlas-*' | sed 's/^/unit file: /'
  systemctl list-units --all --no-legend 'atlas-*' | sed 's/^/unit: /'
  for p in /var/lib/atlas-crew /var/lib/atlas-cm /usr/local/lib/atlas-crew /etc/atlas-crew /etc/systemd/system/atlas-* /run/atlas-crew /home/atlas-crew; do
    [ -e \"\$p\" ] && echo \"path: \$p\"
  done
  nft list tables 2>/dev/null | grep atlas | sed 's/^/nft: /'
  ip -o link 2>/dev/null | grep -E ' vh-' | sed 's/^/link: /'
  iptables -S DOCKER-USER 2>/dev/null | grep -E 'vh-' | sed 's/^/docker-user: /'
  ps -eo user:30,args | grep -E '^atlas-(crew|cm-)' | sed 's/^/process: /'
  true")
if [[ -n $left ]]; then
  printf '%s\n' "$left" >&2
  fail "uninstall left things behind (above)"
fi
echo "clean: no user, group, unit, file, firewall table, veth or process of the crew server remains"
