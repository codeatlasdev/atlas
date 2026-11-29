#!/bin/bash
# exp.sh <label> <kind: editor|chat> <js to run after focus, may be empty>
cd "$(dirname "$0")"; export GTI_DIR=${GTI_DIR:-$HOME/.cache/xc2-run} GTI_BIN=${GTI_BIN:-$HOME/.cache/XtermCaret/bin}; I=./inst.sh; B=$GTI_BIN
end=$(( $(date +%s) + 3600 )); while :; do l=$(cut -d' ' -f1 /proc/loadavg); awk -v l=$l 'BEGIN{exit !(l<2)}' && break; [ $(date +%s) -gt $end ] && { echo "load timeout"; exit 1; }; sleep 10; done
mkdir -p /tmp/xc-proj; printf 'hello\nworld\n' > /tmp/xc-proj/a.txt
GTI_ATLAS=$B/atlas-${XB:-fix1} $I up $B/${XB:-fix1} ATLAS_GPU_TERMINAL=0 >/dev/null 2>&1
$I dbg eval 'const a = window.__atlas; await window.__TAURI_INTERNALS__.invoke("projects_add", { root: "/tmp/xc-proj" }); await a.store.refresh(); const id = a.store.projects.find((p) => p.root === "/tmp/xc-proj").id; a.shell.select(a.shell.landing(id)); await new Promise((r) => setTimeout(r, 2500)); document.querySelectorAll("[aria-label=\"Dismiss checklist\"],[aria-label=\"Dismiss\"]").forEach(b=>b.click()); return id' >/dev/null
case $2 in
editor) $I dbg eval 'const a=window.__atlas; a.ws.openTab(a.ws.selected.id,{kind:"editor",label:"a.txt",path:"a.txt"}); await new Promise(r=>setTimeout(r,4000)); const c=document.querySelector(".cm-content"); c&&c.focus(); return !!c' >/dev/null;;
chat) $I dbg eval 'const a=window.__atlas; await a.ws.newTerminal(a.store.projects[0].id,{argv:["sh","-c","sleep 2; echo \"{\\\"type\\\":\\\"ready\\\"}\"; sleep 3600"],chat:true,label:"chat"}); let t; await new Promise(r=>setTimeout(r,4000)); for(let i=0;i<20&&!t;i++){await new Promise(r=>setTimeout(r,500)); t=document.querySelector("textarea[placeholder^=Message]")} t&&t.focus(); return !!t' >/dev/null;;
esac
[ -n "$3" ] && $I dbg eval "$3" >/dev/null
foc=$($I dbg eval 'const e=document.activeElement; return e.tagName+"."+e.className.toString().slice(0,30)' | tr -d '"')
sleep 20
r=$(./prof.py 30 ${GTI_OUT:-/tmp}/exp.jsonl "$1|focus=$foc")
echo "$1 focus=$foc :: $(echo "$r" | head -1)"
$I down
