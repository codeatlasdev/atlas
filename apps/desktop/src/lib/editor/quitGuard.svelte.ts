/**
 * Quitting with edits that are not on disk asks first: the shell is told when there are any (`app_unsaved`), holds the
 * quit and hands it back here. Loaded with the first editor, so there is nothing to lose while it is not.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { docs } from "#lib/editor/docs.svelte.ts";

const tell = (unsaved: boolean) => invoke("app_unsaved", { unsaved })?.catch(() => {});

/** The shell held a quit (or a restart into an update): say it arrived, ask, then let it through. */
async function onQuit(reason: "quit" | "relaunch") {
	// First of all: a request nobody acknowledges lets the next quit through (a hung page never traps the app).
	void invoke("app_quit_seen")?.catch(() => {});
	const { settle } = await import("#lib/shell/closeGuard.ts");
	if (!(await settle([...docs.keys()]))) return;
	await invoke(reason === "relaunch" ? "relaunch" : "app_quit", { answered: true });
}

let stop: (() => void) | undefined;

/** Listen for held quits and tell the shell what is unsaved. Idempotent; the result undoes it. */
export function startQuitGuard(): () => void {
	if (stop) return stop;
	const off = listen<"quit" | "relaunch">("app://quit-requested", (e) => void onQuit(e.payload));
	off?.catch(() => {});
	const end = $effect.root(() => {
		let last = false;
		$effect(() => {
			let unsaved = false;
			for (const d of docs.values()) unsaved = d.dirty || unsaved;
			if (unsaved !== last) void tell((last = unsaved));
		});
	});
	return (stop = () => {
		stop = undefined;
		end();
		void off?.then((u) => u());
	});
}
