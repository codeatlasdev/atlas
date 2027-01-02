/**
 * What ending a terminal would end, in the person's words. Every place that ends one asks here first: closing,
 * restarting, moving an agent to its chat, the pressure panel, removing a worktree or a project (#1573).
 * What the app loads at startup imports it with `await import()`: a static import would put it in the startup bundle
 * (`bundle-budget.json`). A failed load stops the action, so nothing ends unasked.
 */
import { host } from "#lib/host.ts";
import { list } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";
import { choiceDialog, confirmDialog } from "#lib/stores/ask.svelte.ts";
import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";

export interface Loss {
	name: string;
	/** hostd could tell; when it could not, nothing is assumed stopped. */
	known: boolean;
	helpers: number;
	commandCount: number;
	commands: string[];
}

/** `null`: ending it loses nothing (a shell at its prompt, an agent at rest with nothing under it, an ended one). */
export async function lossOf(t: Tab): Promise<Loss | null> {
	if (!t.pty || t.watch || t.pty in ws.exited) return null;
	const unknown: Loss = { name: t.label, known: false, helpers: 0, commandCount: 0, commands: [] };
	const r = await host.ptyRunning(t.pty).catch(() => null);
	// A host that will not say is not a host saying nothing runs, unless it no longer has the terminal.
	if (!r) return ws.ended(t) === "gone" ? null : unknown;
	if (!r.loses) return null;
	return {
		name: r.name ?? t.label,
		known: r.known,
		helpers: r.helpers,
		commandCount: r.command_count ?? r.commands.length,
		commands: r.commands,
	};
}

export async function lossesOf(tabs: Tab[]): Promise<Loss[]> {
	return (await Promise.all(tabs.map(lossOf))).filter((l): l is Loss => !!l);
}

/** "omp has 6 helpers working and 1 command running". */
export function lossLine(l: Loss): string {
	const has = [
		l.helpers ? m.shell_commands_loss_helpers({ count: l.helpers }) : "",
		l.commandCount ? m.shell_commands_loss_commands({ count: l.commandCount }) : "",
	].filter(Boolean);
	if (has.length) return m.shell_commands_loss_has({ name: l.name, what: list(has) });
	return l.known
		? m.shell_commands_still_running({ name: l.name })
		: m.shell_commands_cannot_tell({ name: l.name });
}

/** The lines under a question: each terminal that would lose something, and the commands by name. */
export function lossDetails(losses: Loss[]): string[] {
	return losses.flatMap((l) => [
		...(losses.length > 1 ? [lossLine(l)] : []),
		...l.commands.map((c) => `• ${c}`),
	]);
}

/**
 * Ask before ending `losses`; `true` when there is nothing to lose. The answer that keeps everything comes first.
 * `after` says what follows a yes.
 */
export async function confirmLoss(
	losses: Loss[],
	opts: { confirmLabel: string; after: string },
): Promise<boolean> {
	if (!losses.length) return true;
	return confirmDialog(question(losses), {
		description: [...lossDetails(losses), opts.after].join("\n"),
		confirmLabel: opts.confirmLabel,
		cancelLabel: m.shell_commands_loss_keep(),
		destructive: true,
	});
}

const question = (losses: Loss[]) =>
	losses.length === 1 ? lossLine(losses[0]) : m.shell_commands_loss_many({ count: losses.length });

/** As {@link confirmLoss} for a close, which can also leave the programs running (`"other"`). */
export async function confirmClose(
	losses: Loss[],
	opts: { confirmLabel: string; after: string },
): Promise<boolean | "other"> {
	if (!losses.length) return true;
	return choiceDialog(question(losses), {
		description: [...lossDetails(losses), opts.after].join("\n"),
		confirmLabel: opts.confirmLabel,
		cancelLabel: m.shell_commands_loss_keep(),
		otherLabel: m.sidebar_keep_running(),
	});
}
