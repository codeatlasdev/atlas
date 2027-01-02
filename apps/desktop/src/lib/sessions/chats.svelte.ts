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

/** The chats that had a row last time: drawn before hostd answers, so that no row moves under the pointer. */
const SEEN = "atlas.chats.seen";

function seen(): KeptChat[] {
	try {
		const list = JSON.parse(globalThis.localStorage?.getItem(SEEN) ?? "[]");
		return Array.isArray(list) ? list : [];
	} catch {
		return [];
	}
}

/** A burst of changes of one turn is read once. */
const SETTLE_MS = 400;

class Chats {
	list = $state.raw<KeptChat[]>(seen());
	/** hostd has said what it has: until then the list is what was seen last. */
	answered = $state(false);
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

	/** Which of them have a row of their own: only those are kept for the next start, without what runs. */
	keep(listed: ReadonlySet<string>): void {
		const rows = this.list.filter((c) => listed.has(`chat:${c.conversation}`));
		globalThis.localStorage?.setItem(SEEN, JSON.stringify(rows.map(({ state: _, ...c }) => c)));
	}

	#soon(): void {
		clearTimeout(this.#timer);
		this.#timer = setTimeout(() => void this.load(), SETTLE_MS);
	}

	async load(): Promise<void> {
		// A host that does not answer has its own notice: what was read stays.
		const reply = await hostCall<{ chats?: KeptChat[] }>("chat_list", {}).catch(() => null);
		if (!reply?.chats) return;
		this.list = dedupeBy(
			reply.chats.filter((c) => !!c.agent),
			(c) => c.conversation,
		);
		this.answered = true;
	}
}

export const chats = new Chats();
