/**
 * The questions before something is closed or quit: a program or a busy agent that closing would end, and edits that
 * could not be saved. Loaded when there is something to ask about (`closeTab.ts`).
 */
import { mount, unmount } from "svelte";
import { toast } from "@codeatlasdev/ui";
import UnsavedDialog from "#lib/components/UnsavedDialog.svelte";
import { docs, type OpenDoc } from "#lib/editor/docs.svelte.ts";
import { m } from "#lib/i18n/m.ts";
import { confirmClose, lossesOf } from "#lib/shell/loses.ts";
import { undoAction } from "#lib/shell/notice.svelte.ts";
import { detach } from "#lib/stores/closedTabs.svelte.ts";
import { HOLD_MS, ws, type Tab } from "#lib/stores/workspace.svelte.ts";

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

/** Close `ids` (pinned tabs already left out), asking once about what would end and once about unsaved edits. */
export async function closeAsking(ids: string[]) {
	const tabs = ids.map((id) => ws.tab(id)).filter((t): t is Tab => !!t);
	const answer = await confirmClose(await lossesOf(tabs), {
		confirmLabel: ids.length === 1 ? m.shell_commands_close_tab() : m.shell_commands_close_tabs(),
		after: m.shell_commands_loss_can_undo({ seconds: HOLD_MS / 1000 }),
	});
	if (!answer || !(await settle(ids))) return;
	// Kept running: each terminal with a program leaves its row, the rest close as ever.
	closeHeld(answer === "other" ? tabs.filter((t) => !detach(t.id)) : tabs);
}

/** Close the tabs, holding their programs, and say so once with an Undo. */
function closeHeld(tabs: Tab[]) {
	const live = tabs.filter((t) => t.pty && !t.watch && !(t.pty in ws.exited));
	const names = live.map((t) => t.label);
	const undo = live.map((t) => ws.closeHeld(t.id));
	for (const t of tabs) if (!live.includes(t)) ws.closeTab(t.id);
	if (!live.length) return;
	toast.info(
		live.length === 1
			? m.shell_commands_loss_closed({ name: names[0] })
			: m.shell_commands_loss_closed_many({ count: live.length }),
		{
			duration: HOLD_MS,
			action: undoAction(m.common_action_undo(), m.shell_toasts_undone(), async () => {
				// Last closed, first back: each lands where the one before it left room.
				let all = true;
				for (const back of [...undo].reverse()) all = (await back()) && all;
				if (!all) toast.error(m.shell_commands_loss_too_late());
				return all;
			}),
		},
	);
}
