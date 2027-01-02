/** Ending what a closed row says still runs. */
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { confirmDialog } from "#lib/stores/ask.svelte.ts";
import type { Tab } from "#lib/stores/workspace.svelte.ts";
import { chats, type KeptChat } from "./chats.svelte.ts";

/** Every end is asked first: what runs in it stops, and there is no Undo. */
const sure = (name: string, facts: string[]) =>
	confirmDialog(m.sidebar_end_title({ name }), {
		description: facts.join("\n"),
		confirmLabel: m.sidebar_end(),
		destructive: true,
	});

export async function endChat(chat: KeptChat, name: string): Promise<void> {
	if (!(await sure(name, [m.sidebar_end_body()]))) return;
	try {
		await hostCall("chat_close", { conversation: chat.conversation });
	} catch (e) {
		toast.error(errText(e));
	}
	await chats.load();
}

/** A terminal with no tab to close. `false`: left running. */
export async function askEndTerminal(tab: Tab, name: string): Promise<boolean> {
	const { lossesOf, lossLine, lossDetails } = await import("#lib/shell/loses.ts");
	const losses = await lossesOf([tab]);
	return sure(name, [...losses.map(lossLine), ...lossDetails(losses), m.shell_commands_loss_ends_now()]);
}
