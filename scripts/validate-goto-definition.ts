// End-to-end check of ⌘-click go to definition in a *debug* Atlas Desktop (`bun run desktop:dev`),
// driven through the debug bridge: it dispatches DOM events inside the webview (never OS input) on the
// real CodeMirror view, then asserts the active tab, its path and the selected range.
//
//   bun scripts/validate-goto-definition.ts <worktree-id> <rel-file> <needle> [expect-path-suffix] [shot-dir]
//
// <needle> is a piece of text in <rel-file> whose first identifier is ⌘-clicked. The script waits for
// the language server, checks the ⌘-hover underline, clicks, then checks where the app landed.
// Exit 0 = landed in <expect-path-suffix> (default: any other file) with the symbol selected.
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { which } from "./lib/proc";

const [worktree, file, needle, expect = "", shots = "/tmp/goto-shots"] = process.argv.slice(2);
if (!worktree || !file || !needle) {
  console.error("usage: bun scripts/validate-goto-definition.ts <worktree-id> <rel-file> <needle> [expect-path-suffix] [shot-dir]");
  process.exit(1);
}
mkdirSync(shots, { recursive: true });
/** `atlas desktop debug …`: stdout, or null when it failed. */
function debug(...args: string[]): string | null {
  const p = Bun.spawnSync([which("atlas") ?? "atlas", "desktop", "debug", ...args], { stderr: "inherit" });
  return p.exitCode === 0 ? p.stdout.toString().trim() : null;
}
// Values go into the page's JavaScript as JSON string literals.
const [WT, FILE, NEEDLE] = [worktree, file, needle].map((v) => JSON.stringify(v));

console.log(`== open ${file} (the live stores, never a re-imported module)`);
if (debug("eval", `window.__atlas.ws.reveal(${WT}, t => t.kind === 'editor' && t.path === ${FILE}, { kind: 'editor', label: ${FILE}.split('/').pop(), path: ${FILE} }); return 'opened'`) === null) process.exit(1);

console.log("== wait for the editor and its language server (up to 120s; the bridge caps one eval at ~10s, so poll from here)");
const ready = `
const a = window.__atlas;
const abs = a.ws.worktree(${WT}).path + '/' + ${FILE};
const mine = a.lsp.servers.filter(s => abs.startsWith(s.root + '/'));
const doc = a.docOf(abs);
return JSON.stringify({
  ready: a.editors.has(${WT} + ':' + ${FILE}) && !!doc?.open && mine.some(s => s.state === 'ready'),
  servers: a.lsp.servers.map(s => s.name + ':' + s.state + (s.progress ? '(' + s.progress + ')' : '')),
});`;
/** `eval` prints the JSON of the page's return value, itself a JSON string. */
const parsed = <T>(out: string): T => JSON.parse(JSON.parse(out) as string) as T;
const deadline = Date.now() + 120_000;
let last = "";
for (;;) {
  const out = debug("eval", ready);
  let state: { ready: boolean; servers: string[] } | undefined;
  try {
    if (out) state = parsed(out);
  } catch {}
  const line = state ? `${state.ready} ${state.servers.join(", ")}` : "";
  if (line && line !== last) console.log(`   ${(last = line)}`);
  if (state?.ready) break;
  if (Date.now() >= deadline) {
    console.log("FAIL: language server never became ready");
    process.exit(1);
  }
  await Bun.sleep(1000);
}

console.log("== ⌘-hover underline, ⌘-click, assert the landing");
const result = debug(
  "eval",
  `
const key = ${WT} + ':' + ${FILE};
const view = window.__atlas.editors.get(key);
const needle = ${NEEDLE};
const at = view.state.doc.toString().indexOf(needle);
if (at < 0) return 'FAIL: needle not found';
const word = /[\\p{L}\\p{N}_$]+/u.exec(needle)[0];
const pos = at + needle.indexOf(word) + Math.floor(word.length / 2);
view.dispatch({ effects: view.constructor.scrollIntoView(pos, { y: 'center' }) });
await new Promise(r => setTimeout(r, 200));
const c = view.coordsAtPos(pos);
const ev = (type, extra) => new MouseEvent(type, { bubbles: true, cancelable: true, clientX: c.left + 1, clientY: (c.top + c.bottom) / 2, button: 0, metaKey: true, view: window, ...extra });
const target = view.contentDOM;
target.dispatchEvent(ev('mousemove'));
await new Promise(r => setTimeout(r, 150));
const underlined = !!view.dom.querySelector('.cm-lsp-link');
target.dispatchEvent(ev('mousedown'));
target.dispatchEvent(ev('mouseup'));
target.dispatchEvent(ev('click'));
await new Promise(r => setTimeout(r, 2500));
const ws = window.__atlas.ws;
const tab = ws.tab(ws.focusedGroup(ws.selected.id).activeTab);
const nowView = window.__atlas.editors.get(tab.worktreeId + ':' + tab.path);
const sel = nowView?.state.selection.main;
return JSON.stringify({
  underlined,
  tabPath: tab.path,
  selected: sel && nowView.state.sliceDoc(sel.from, sel.to),
  line: sel && nowView.state.doc.lineAt(sel.from).number,
});
`,
);
if (result === null) process.exit(1);
console.log(result);
writeFileSync(join(shots, "result.json"), `${result}\n`);
debug("shot", join(shots, "after-click.png"));

let landed: { underlined: boolean; tabPath: string; selected?: string } | undefined;
try {
  landed = parsed(result);
} catch {}
const ok = !!landed && landed.underlined && !!landed.selected && (expect ? landed.tabPath.endsWith(expect) : landed.tabPath !== file);
console.log(ok ? "PASS" : "FAIL", landed ?? result);
process.exit(ok ? 0 : 1);
