#!/bin/bash
cd "$(dirname "$0")"; export GTI_DIR=${GTI_DIR:-$HOME/.cache/xc2-run} GTI_BIN=${GTI_BIN:-$HOME/.cache/XtermCaret/bin}; I=./inst.sh; D=$GTI_DIR; BIN=$1; AT=$2
mkdir -p /tmp/xc-proj
GTI_ATLAS=$AT $I up $BIN ATLAS_GPU_TERMINAL=0 XC_NOIME=1 >/dev/null 2>&1
. $D/env
W="env -i PATH=$PATH LANG=C.UTF-8 XDG_RUNTIME_DIR=$D/run WAYLAND_DISPLAY=$WAYLAND_DISPLAY"
$I dbg eval 'const a = window.__atlas; await window.__TAURI_INTERNALS__.invoke("projects_add", { root: "/tmp/xc-proj" }); await a.store.refresh(); const id = a.store.projects.find((p) => p.root === "/tmp/xc-proj").id; a.shell.select(a.shell.landing(id)); await new Promise((r) => setTimeout(r, 2500)); document.querySelectorAll("[aria-label=\"Dismiss checklist\"],[aria-label=\"Dismiss\"]").forEach(b=>b.click()); await a.ws.newTerminal(id,{argv:["bash","-c","stty raw -echo; exec cat > /tmp/xc-typed.bin"],label:"t"}); await new Promise((r) => setTimeout(r, 3000)); const ta=document.querySelector(".xterm-helper-textarea"); ta.focus(); window.__log=[]; const P=HTMLTextAreaElement.prototype; const d=Object.getOwnPropertyDescriptor(P,"value"); Object.defineProperty(ta,"value",{get(){return d.get.call(ta)},set(v){window.__log.push("value="+JSON.stringify(v)+" "+new Error().stack.split("\n").slice(1,3).join("<")); d.set.call(ta,v)}}); const ss=ta.setSelectionRange.bind(ta); ta.setSelectionRange=(a1,b1,c1)=>{window.__log.push("setSel "+a1+"-"+b1+" "+new Error().stack.split("\n").slice(1,3).join("<")); return ss(a1,b1,c1)}; for (const t of ["keydown","keyup","keypress","input","focus","blur","select","mousedown","click"]) ta.addEventListener(t,e=>window.__log.push("ev "+t+" "+(e.key||"")+" sel="+ta.selectionStart+"-"+ta.selectionEnd),true); document.addEventListener("selectionchange",()=>window.__log.push("selectionchange "+ta.selectionStart+"-"+ta.selectionEnd+" active="+(document.activeElement===ta))); return 1' >/dev/null
$W wl-copy --primary SENTINEL-PRIMARY; sleep 0.5
echo "before: [$($W wl-paste --primary -t text/plain 2>&1 | head -c 30)]"
pp() { echo "$1: [$($W wl-paste --primary -t text/plain 2>&1 | head -c 30)]"; }
for step in 'wtype H' 'wtype ello' 'wtype -k space' 'wtype -k BackSpace' 'wtype -k Left' 'wtype -k Right' 'wtype é'; do $W $step; sleep 0.7; pp "$step"; done
$I dbg eval 'return window.__log.join("\n")' | sed 's/\\n/\n/g' | cut -c1-250
$I down
