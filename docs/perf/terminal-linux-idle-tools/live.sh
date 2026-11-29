#!/bin/bash
# live.sh <desktop bin> <atlas bin> <ime|plain>: typing, UTF-8, Backspace, arrows, (fcitx5 pinyin), paste, PRIMARY on a focused xterm.js terminal (private sway [+ private fcitx])
cd "$(dirname "$0")"; export GTI_DIR=${GTI_DIR:-$HOME/.cache/xc2-run} GTI_BIN=${GTI_BIN:-$HOME/.cache/XtermCaret/bin}; I=./inst.sh; D=$GTI_DIR
BIN=$1; AT=$2; MODE=$3
rm -f /tmp/xc-typed.bin; mkdir -p /tmp/xc-proj
if [ $MODE = ime ]; then PRE=$PWD/fcitx-pre.sh; IMENV=GTK_IM_MODULE=wayland; else PRE=; IMENV=XC_NOIME=1; fi
GTI_PRE=$PRE GTI_ATLAS=$AT $I up $BIN ATLAS_GPU_TERMINAL=0 $IMENV >/dev/null 2>&1
. $D/env
W="env -i PATH=$PATH LANG=C.UTF-8 XDG_RUNTIME_DIR=$D/run WAYLAND_DISPLAY=$WAYLAND_DISPLAY"
$I dbg eval 'const a = window.__atlas; await window.__TAURI_INTERNALS__.invoke("projects_add", { root: "/tmp/xc-proj" }); await a.store.refresh(); const id = a.store.projects.find((p) => p.root === "/tmp/xc-proj").id; a.shell.select(a.shell.landing(id)); await new Promise((r) => setTimeout(r, 2500)); document.querySelectorAll("[aria-label=\"Dismiss checklist\"],[aria-label=\"Dismiss\"]").forEach(b=>b.click()); await a.ws.newTerminal(id,{argv:["bash","-c","stty raw -echo; exec cat > /tmp/xc-typed.bin"],label:"t"}); await new Promise((r) => setTimeout(r, 3000)); document.querySelector(".xterm-helper-textarea").focus(); return 1' >/dev/null
st() { $I dbg eval 'const t=document.activeElement; return t.className+"|"+JSON.stringify(t.value)+"|"+t.selectionStart+"-"+t.selectionEnd' | tr -d '\\'; }
pr() { echo "   primary=[$($W wl-paste --primary 2>&1 | head -c 40)]"; }
$W wl-copy --primary SENTINEL-PRIMARY; sleep 0.5
echo "start: $(st)"; pr
if [ $MODE = plain ]; then
 $W wtype "Hello wor"; $W wtype -k BackSpace; $W wtype "ld "; sleep 0.5; echo "typed: $(st)"; pr
 $W wtype "é ç ñ ü 你"; $W wtype -k Left; $W wtype -k Right; $W wtype -M ctrl -k c -m ctrl; $W wtype " end"; sleep 1; echo "typed2: $(st)"; pr
else
 $W wtype "nihao"; sleep 1; echo "preedit: $(st)"; pr; $W wtype -k space; sleep 1; echo "committed: $(st)"; pr
 $W wtype "women"; sleep 0.5; $W wtype -k Return; sleep 1; echo "enter-commit: $(st)"; pr
 $W wtype "zhongwen"; sleep 0.5; $W wtype -k BackSpace; $W wtype -k BackSpace; sleep 0.5; $W wtype -k space; sleep 1; echo "edit+commit: $(st)"
fi
$W wl-copy "PASTE one
two"
$W wtype -M ctrl -M shift -k v -m shift -m ctrl; sleep 1; echo "ctrl+shift+v: $(st)"
$W wl-copy --primary "MIDDLE-PASTE"; sleep 0.3
SW="env -i PATH=$PATH SWAYSOCK=$SWAYSOCK"
RECT=$($SW swaymsg -t get_tree | python3 -c 'import json,sys
def w(n):
  if n.get("app_id") and n.get("pid"): return n
  for c in n.get("nodes",[])+n.get("floating_nodes",[]):
    r=w(c)
    if r: return r
r=w(json.load(sys.stdin))["rect"]; print(r["x"]+r["width"]//2, r["y"]+r["height"]//2)')
set -- $RECT
$SW swaymsg "seat - cursor set $1 $2" >/dev/null; $SW swaymsg "seat - cursor press button2" >/dev/null; $SW swaymsg "seat - cursor release button2" >/dev/null; sleep 1
echo "middle-click: $(st)"; pr
$W wtype -k Return; sleep 1
echo "bytes: $(od -An -c /tmp/xc-typed.bin | tr -s ' ' | tr -d '\n')"
echo "text: $(cat /tmp/xc-typed.bin | tr '\r\033\177' '|~<' )"
echo "zwsp bytes sent: $(grep -c $'\xe2\x80\x8b' /tmp/xc-typed.bin)"
$I down
