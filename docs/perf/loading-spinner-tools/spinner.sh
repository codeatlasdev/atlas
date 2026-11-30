#!/bin/bash
# spinner.sh <desktop bin> <atlas bin> <case> <out.jsonl> [label]
# BLUR=1 blurs the focused field (the chat composer) before the window.
# case = pr-loading (a `gh` that never answers) | chat-waiting (stand-in that never says ready) | chat-ready (fake omp, ready, idle) | service-starting (Panel, service never ready)
# A chat that never says ready is ended about 60 s after it opened (cause not found), so the 30 s window starts 12 s after the tab opens.
# Needs GTI_BIN/GTI_DIR as for terminal-linux-idle-tools/inst.sh (its atlas CLI lives in $GTI_BIN/atlas).
cd "$(dirname "$0")"; export GTI_DIR=${GTI_DIR:-$HOME/.cache/csc-run} GTI_BIN=${GTI_BIN:-$HOME/.cache/ChatSpinnerCpu/bin}
FAKE=$(cd ../../../scripts/fixtures/linux-idle && pwd)/fake-omp.py
BIN=$1; AT=$2; C=$3; OUT=$4; L=${5:-}; T=../terminal-linux-idle-tools; I=$T/inst.sh
end=$(( $(date +%s) + 3600 )); while :; do l=$(cut -d' ' -f1 /proc/loadavg); awk -v l=$l 'BEGIN{exit !(l<2)}' && break; [ $(date +%s) -gt $end ] && { echo "load timeout"; exit 1; }; sleep 15; done
rm -rf /tmp/csc-proj; mkdir -p /tmp/csc-proj; cd /tmp/csc-proj; git init -q; printf 'hello\n' > a.txt
[ $C = service-starting ] && printf 'name: csc\nservices:\n  api:\n    command: sleep 3600\n    port: 59123\n    start_timeout: 0\n' > atlas.yaml
if [ $C = pr-loading ]; then
  git -C /tmp/csc-proj add a.txt && git -C /tmp/csc-proj -c user.name=t -c user.email=t@t commit -qm c && git -C /tmp/csc-proj remote add origin git@github.com:acme/csc.git
  mkdir -p /tmp/csc-fakebin; printf '#!/bin/sh\n[ "$1 $2" = "auth status" ] && exit 0\nexec sleep 3600\n' > /tmp/csc-fakebin/gh; chmod +x /tmp/csc-fakebin/gh; export PATH=/tmp/csc-fakebin:$PATH
fi
cd - >/dev/null
GTI_ATLAS=$AT $I up $BIN ATLAS_GPU_TERMINAL=0 >/dev/null 2>&1
$I dbg eval 'const a = window.__atlas; await window.__TAURI_INTERNALS__.invoke("projects_add", { root: "/tmp/csc-proj" }); await a.store.refresh(); const id = a.store.projects.find((p) => p.root === "/tmp/csc-proj").id; a.shell.select(a.shell.landing(id)); await new Promise((r) => setTimeout(r, 2500)); document.querySelectorAll("[aria-label=\"Dismiss checklist\"],[aria-label=\"Dismiss\"]").forEach(b=>b.click()); return id' >/dev/null
case $C in
chat-waiting) $I dbg eval 'const a=window.__atlas; await a.ws.newTerminal(a.store.projects[0].id,{argv:["sleep","3600"],chat:true,label:"chat"}); await new Promise(r=>setTimeout(r,12000)); return 1' >/dev/null;;
chat-ready) $I dbg eval 'const a=window.__atlas; await a.ws.newTerminal(a.store.projects[0].id,{argv:["python3","'$FAKE'","--mode","rpc-ui","--stream-file","/tmp/csc-nostream"],chat:true,agent:"omp",label:"chat"}); await new Promise(r=>setTimeout(r,12000)); return 1' >/dev/null;;
pr-loading) $I dbg eval 'const a=window.__atlas; const wt=a.ws.selected; a.ws.openTab(wt.id,{kind:"pr",label:"PR"}); await new Promise(r=>setTimeout(r,12000)); return 1' >/dev/null;;
service-starting) $I dbg eval 'const a=window.__atlas; const id=a.store.projects[0].id; await window.__TAURI_INTERNALS__.invoke("stack_start",{id,services:[],profiles:[]}); await new Promise(r=>setTimeout(r,12000)); return 1' >/dev/null;;
esac
[ -n "$BLUR" ] && $I dbg eval 'document.activeElement.blur(); return document.activeElement.tagName' >/dev/null
info=$($I dbg eval 'const sp=document.querySelectorAll(".ca-spinner").length; const ring=document.querySelectorAll(".ring.s-starting").length; return JSON.stringify({spinners:sp,startingRings:ring,running:document.getAnimations().filter(a=>a.playState==="running").map(a=>a.animationName).slice(0,5),composer:!!document.querySelector("textarea[placeholder^=Message]"),text:(document.querySelector(".center")?.textContent||"").trim().slice(0,40),ended:/Process ended/.test(document.body.innerText)})' | tr -d '\\')
r=$($T/prof.py 30 $OUT "$C $L $info")
echo "$C $L $info :: $(echo "$r" | head -1)"
echo "$r" | sed -n 2,4p
$I down
