/** Ending what a closed row says still runs. */
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { confirmDialog } from "#lib/stores/ask.svelte.ts";
import { chats, type KeptChat } from "./chats.svelte.ts";

/** An engine at rest is ended at once: nothing is lost. One with work, helpers or a question is asked about first. */
export async function endChat(chat: KeptChat, name: string): Promise<void> {
	const conversation = chat.conversation;
	try {
		const { suspended } = await hostCall<{ suspended: boolean }>("chat_suspend", { conversation });
		if (!suspended) {
			const ok = await confirmDialog(m.sidebar_end_title({ name }), {
				description: m.sidebar_end_body(),
				confirmLabel: m.sidebar_end(),
				destructive: true,
			});
			if (!ok) return;
			await hostCall("chat_close", { conversation });
		}
	} catch (e) {
		toast.error(errText(e));
	}
	await chats.load();
}
