/**
 * The questions before something is closed or quit: a program or a busy agent that closing would end, and edits that
 * could not be saved. Loaded when there is something to ask about (`closeTab.ts`).
 */
import { mount, unmount } from "svelte";
import UnsavedDialog from "#lib/components/UnsavedDialog.svelte";
import { docs, type OpenDoc } from "#lib/editor/docs.svelte.ts";
import { host } from "#lib/host.ts";
import { list } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { confirmDialog } from "#lib/stores/ask.svelte.ts";
import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";

interface Running {
	name: string;
	/** The host said what runs there; false when it would not. */
	known: boolean;
}

/** What closing tab `t` would end; `null` for an idle shell, an agent that is done, or a dead or gone terminal. */
async function runningIn(t: Tab): Promise<Running | null> {
	if (!t.pty || t.watch || t.pty in ws.exited) return null;
	const status = agents.status[t.id];
	const agent = status?.agent ?? t.agent;
	const busy = status && ["working", "waiting", "blocked"].includes(status.state);
	const info = await host.ptyInfo(t.pty).catch(() => null);
	// A host that will not say what runs there is not a host saying nothing does, unless it no longer has the terminal.
	if (!info) return ws.ended(t) === "gone" ? null : { name: t.label, known: false };
	const fg = info.fg?.name.replace(/^-/, "");
	// A busy agent counts whatever its process is called (it is often the tab's own argv[0]).
	if (busy) return agent || fg ? { name: (agent ?? fg)!, known: true } : null;
	const shell = (t.argv?.length ? t.argv[0] : info.argv[0])?.split("/").pop();
	// An agent that is done or idle, whatever its process is called.
	if (!fg || (status && (fg === agent || (t.argv?.length && fg === shell)))) return null;
	// The tab's own command counts too, unless it is a shell sitting at its prompt.
	if (
		fg === shell &&
		(!t.argv?.length || /^(ba|z|fi|da|k|tc|c)?sh$|^(nu|pwsh|powershell|cmd)(\.exe)?$/.test(fg))
	)
		return null;
	return { name: fg, known: true };
}

let asking = false;

/** Ask about `keys`' unsaved edits. `false`: leave everything open. */
export async function settle(keys: string[]): Promise<boolean> {
	const held = keys.map((k) => docs.get(k)).filter((d): d is OpenDoc => !!d);
	await Promise.all(held.map((d) => d.flush()));
	const unsaved = held.filter((d) => d.dirty);
	if (!unsaved.length) return true;
	if (asking) return false;
	asking = true;
	try {
		const choice = await askUnsaved(unsaved.map((d) => d.name));
		if (choice === "keep") return (await Promise.all(unsaved.map((d) => d.keep()))).every(Boolean);
		if (choice === "discard") unsaved.forEach((d) => d.discard());
		return choice === "discard";
	} finally {
		asking = false;
	}
}

function askUnsaved(names: string[]): Promise<"keep" | "discard" | "cancel"> {
	return new Promise((resolve) => {
		const dialog = mount(UnsavedDialog, {
			target: document.body,
			props: {
				names,
				onanswer: (choice: "keep" | "discard" | "cancel") => {
					void unmount(dialog);
					resolve(choice);
				},
			},
		});
	});
}

/** Close `ids` (pinned tabs already left out), asking once about what runs in them and once about unsaved edits. */
export async function closeAsking(ids: string[]) {
	const tabs = ids.map((id) => ws.tab(id)).filter((t): t is Tab => !!t);
	const running = (await Promise.all(tabs.map(runningIn))).filter((r): r is Running => !!r);
	if (running.length) {
		const one = running.length === 1;
		const [{ name, known }] = running;
		const ok = await confirmDialog(
			!one
				? m.shell_commands_still_running_many({ names: list(running.map((r) => r.name)) })
				: known
					? m.shell_commands_still_running({ name })
					: m.shell_commands_cannot_tell({ name }),
			{
				description: one ? m.shell_commands_closing_ends_it() : m.shell_commands_closing_ends_them(),
				confirmLabel: ids.length === 1 ? m.shell_commands_close_tab() : m.shell_commands_close_tabs(),
				destructive: true,
			},
		);
		if (!ok) return;
	}
	if (!(await settle(ids))) return;
	for (const id of ids) ws.closeTab(id);
}
