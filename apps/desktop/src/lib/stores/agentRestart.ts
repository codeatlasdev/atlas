/** Restart of a tab, loaded with the terminal pane (its only caller), not with the app. */

import { invoke } from "@tauri-apps/api/core";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { host } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/**
 * Start an ended (or running) tab again. An agent tab continues its session: replaying the launch argv would open an
 * empty one and send the first prompt again (#1439).
 * Resolves to why omp could not move the session to the tab's folder, when it could not (the caller says so).
 */
export async function restartTab(tabId: string): Promise<string | null> {
	const t = ws.tab(tabId);
	// Restarting a terminal that still runs ends what is in it.
	if (t?.pty && !ws.ended(t)) {
		const { confirmLoss, lossesOf } = await import("#lib/shell/loses.ts");
		const ok = await confirmLoss(await lossesOf([t]), {
			confirmLabel: m.settings_host_action_restart(),
			after: m.shell_commands_loss_ends_now(),
		});
		if (!ok) return null;
	}
	// Back after a reboot: nothing is allowed that the person did not allow again.
	const lost = !!(t?.pty && ws.ptys[t.pty]?.returned);
	// Lost with a command registered: that continues it under its old screen; a new tab's command would not.
	if (t?.pty && !t.watch && ws.ptys[t.pty]?.returned?.command.kind === "resume") {
		await host.ptyResume(t.pty).catch((e) => ws.fail(e));
		await ws.syncPtys();
		return null;
	}
	let notMoved: string | null = null;
	if (t?.agent && !t.watch && !ws.hostDown) {
		// Only a tab the user took to another worktree moves its session, and not once the agent left there too:
		// otherwise it continues where the agent was (`/move`), which is where `--resume` goes.
		const move = t.moveSession && !agents.place(t).moved;
		try {
			const cwd = t.cwd ?? ws.worktree(t.worktreeId)?.path;
			const cmd = await invoke<{
				argv: string[];
				env: Record<string, string>;
				resume?: string | null;
				notMoved?: string | null;
			}>("agent_command", {
				agent: t.agent,
				tabId,
				worktreeId: t.worktreeId,
				prompt: null,
				resume: t.session ?? null,
				...(lost && { ask: true }),
				cwd: (move && cwd) || null,
			});
			notMoved = cmd.notMoved ?? null;
			// omp's session file now says the new folder; Codex records it only with its next turn, so its tab keeps
			// naming it (`--cd`).
			if (!notMoved && t.agent === "omp") delete t.moveSession;
			// The moved copy is the session from here on, also before the agent says anything in it.
			if (cmd.resume) t.session = cmd.resume;
			// Typed by hand or not, from here on the terminal runs the agent itself.
			delete t.typed;
			t.argv = cmd.argv;
			t.env = cmd.env;
			if (cwd) void invoke("agent_bind", { pane: tabId, agent: t.agent, cwd }).catch(() => {});
		} catch (e) {
			return (toast.error(errText(e)), null);
		}
	}
	await ws.restart(tabId);
	return notMoved;
}
