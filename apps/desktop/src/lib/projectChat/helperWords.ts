/** Owns: the person's words for a helper of a conversation: straight to it, or through the main agent. */
import type { Conversation } from "./conversation.ts";
import type { Outbox } from "./outbox.ts";

export class HelperWords {
	/** The id of each message not settled yet, so the same words pressed again are never written twice. */
	#telling = new Map<string, string>();

	constructor(
		private conversation: Conversation,
		private outbox: Outbox,
		private offline: (e: unknown) => boolean,
	) {}

	/** To one helper that runs (`capabilities.helpers: direct`). Throws what hostd refused. */
	async tell(helper: string, text: string): Promise<string> {
		const key = `${helper}\n${text}`;
		const client_id = this.#telling.get(key) ?? crypto.randomUUID();
		this.#telling.set(key, client_id);
		try {
			const args = { conversation: this.conversation.id, client_id, helper, text };
			const r = await this.outbox.ask<{ state: string; held?: boolean }>("chat_tell", args);
			this.#telling.delete(key);
			// Held: its own line says so, and says when the helper got it.
			return r.held ? "held" : r.state;
		} catch (e) {
			if (!this.offline(e)) this.#telling.delete(key);
			throw e;
		}
	}

	/** To the main agent, to act on now: into the running answer where the engine can, else after it. */
	async passOn(text: string): Promise<"given" | "queued" | "stuck"> {
		const c = this.conversation;
		if (c.capabilities.steer && c.running !== undefined) {
			await c.steer(text);
			return "given";
		}
		const queued = c.running !== undefined || c.queue.length > 0;
		const id = crypto.randomUUID();
		await c.send(text, [], id);
		const held = this.outbox.unsent.get(id);
		if (held && held.state !== "taken") return "stuck";
		return queued ? "queued" : "given";
	}
}
