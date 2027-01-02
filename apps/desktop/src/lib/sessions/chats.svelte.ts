/**
 * The chats hostd has, as the sidebar needs them: to keep the row of one a person filed or pinned after its tab is
 * closed, and to say what still runs of it (`chat_list`).
 */
import { listen } from "@tauri-apps/api/event";
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";

export interface KeptChat {
	conversation: string;
	agent: string;
	cwd: string;
	title?: string;
	/** Only while a turn or an engine is there. */
	state?: "working" | "waiting" | "idle";
}

/** A burst of changes of one turn is read once. */
const SETTLE_MS = 400;

class Chats {
	list = $state.raw<KeptChat[]>([]);
	#byId = $derived(new Map(this.list.map((c) => [c.conversation, c])));
	#started = false;
	#timer: ReturnType<typeof setTimeout> | undefined;

	of(conversation: string): KeptChat | undefined {
		return this.#byId.get(conversation);
	}

	/** Read now and again at every change hostd tells of. */
	watch(): void {
		if (this.#started) return;
		this.#started = true;
		void this.load();
		void listen<{ ev?: string }>("host://event", (e) => {
			if (e.payload.ev === "agent_session") this.#soon();
		});
		void listen("host://reconnected", () => this.#soon());
	}

	#soon(): void {
		clearTimeout(this.#timer);
		this.#timer = setTimeout(() => void this.load(), SETTLE_MS);
	}

	async load(): Promise<void> {
		// A host that does not answer has its own notice: what was read stays.
		const reply = await hostCall<{ chats?: KeptChat[] }>("chat_list", {}).catch(() => null);
		if (reply?.chats)
			this.list = dedupeBy(
				reply.chats.filter((c) => !!c.agent),
				(c) => c.conversation,
			);
	}
}

export const chats = new Chats();
