#!/bin/bash
# others.sh <desktop bin> <atlas bin> <case> <out.jsonl>: case = none|chat|editor|input
cd "$(dirname "$0")"; export GTI_DIR=${GTI_DIR:-$HOME/.cache/xc2-run} GTI_BIN=${GTI_BIN:-$HOME/.cache/XtermCaret/bin}
BIN=$1; AT=$2; C=$3; OUT=$4; I=./inst.sh
end=$(( $(date +%s) + 3600 )); while :; do l=$(cut -d' ' -f1 /proc/loadavg); awk -v l=$l 'BEGIN{exit !(l<2)}' && break; [ $(date +%s) -gt $end ] && { echo "load timeout"; exit 1; }; sleep 15; done
mkdir -p /tmp/xc-proj; printf 'hello\nworld\n' > /tmp/xc-proj/a.txt
GTI_ATLAS=$AT $I up $BIN ATLAS_GPU_TERMINAL=0 >/dev/null 2>&1
$I dbg eval 'const a = window.__atlas; await window.__TAURI_INTERNALS__.invoke("projects_add", { root: "/tmp/xc-proj" }); await a.store.refresh(); const id = a.store.projects.find((p) => p.root === "/tmp/xc-proj").id; a.shell.select(a.shell.landing(id)); await new Promise((r) => setTimeout(r, 2500)); document.querySelectorAll("[aria-label=\"Dismiss checklist\"],[aria-label=\"Dismiss\"]").forEach(b=>b.click()); return id' >/dev/null
case $C in
chat) $I dbg eval 'const a=window.__atlas; await a.ws.newTerminal(a.store.projects[0].id,{argv:["sleep","3600"],chat:true,label:"chat"}); let t; for(let i=0;i<20&&!t;i++){await new Promise(r=>setTimeout(r,500)); t=document.querySelector("textarea[placeholder^=Message]")} t&&t.focus(); return !!t' >/dev/null;;
editor-blur) $I dbg eval 'const a=window.__atlas; const wt=a.ws.selected; a.ws.openTab(wt.id,{kind:"editor",label:"a.txt",path:"a.txt"}); await new Promise(r=>setTimeout(r,4000)); document.activeElement.blur(); return 1' >/dev/null;;
editor) $I dbg eval 'const a=window.__atlas; const w=a.ws.worktreesOf?.(a.store.projects[0].id)?.[0]; const wt=a.ws.selected; a.ws.openTab(wt.id,{kind:"editor",label:"a.txt",path:"a.txt"}); await new Promise(r=>setTimeout(r,4000)); const c=document.querySelector(".cm-content"); c&&c.focus(); return 1' >/dev/null;;
input) $I dbg eval 'const i=[...document.querySelectorAll("input[type=text],input:not([type]),input[type=search]")].find(e=>e.offsetWidth>0); i&&i.focus(); return 1' >/dev/null;;
esac
foc=$($I dbg eval 'const e=document.activeElement; const r=e.getBoundingClientRect(); return e.tagName+"."+e.className+"|"+(e.placeholder||e.getAttribute("aria-label")||"")+"|"+(e.isContentEditable?"ce":"")+"|hasFocus="+document.hasFocus()+"|rect="+Math.round(r.width)+"x"+Math.round(r.height)+"|sel="+(e.selectionStart??"")+"-"+(e.selectionEnd??"")+"|vis="+document.visibilityState' | tr -d '"')
sleep 25
r=$(./prof.py 30 $OUT "$C|focus=$foc")
echo "$C focus=$foc :: $(echo "$r" | head -1)"
$I down
