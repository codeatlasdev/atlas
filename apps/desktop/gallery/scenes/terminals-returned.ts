/** After a reboot: the one line a worktree is offered, with the commands that would run (#1569). */
import { ws } from "#lib/stores/workspace.svelte.ts";
import { scene } from "../scene.ts";

const tab = (i: number, label: string) => ({
	id: `t${i}`,
	worktreeId: "w",
	kind: "terminal",
	label,
	pty: `p${i}`,
});
const lost = (i: number, argv: string[], line: string) => ({
	pty: `p${i}`,
	cwd: "/projects/loja-orbita",
	argv: [],
	scope: {},
	title: "",
	created_at: 0,
	exited: null,
	pid: 100 + i,
	returned: {
		at_ms: 0,
		cwd: "/projects/loja-orbita",
		restored: true,
		command: { kind: argv.length ? "resume" : "none", argv, line },
	},
});

const SESSION = "/Users/ana/.omp/agent/sessions/loja-orbita/2026-12-28T09-14-02_checkout-com-pix.jsonl";

const tabs = [tab(1, "omp"), tab(2, "Claude Code"), tab(3, "migrations"), tab(4, "Terminal")];
const ptys = [
	lost(1, ["omp", "--resume", SESSION], `omp --resume ${SESSION}`),
	lost(2, ["claude", "--resume", "8f0c2b7e-1d4a"], "claude --resume 8f0c2b7e-1d4a"),
	lost(3, ["./migrate", "--continue", "lote 7"], "./migrate --continue 'lote 7'"),
	lost(4, [], ""),
];

export default scene({
	component: () => import("#lib/components/terminal/ReturnedLine.svelte"),
	props: { worktreeId: "w" },
	// The tab names and the commands are what the host and the workspace hold, not words of the app.
	backend: { host_call: {}, host_pty_list: ptys, "gallery:tabs": tabs },
	setup: () => {
		ws.doc.tabs = tabs as never;
		ws.ptys = Object.fromEntries(ptys.map((p) => [p.pty, p])) as never;
	},
});
