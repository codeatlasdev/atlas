/**
 * The messages of the agents, read when something shows them and then kept by `host://event`: every change of state of
 * a message is one `agent_mail` event.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { errText } from "#lib/api.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import type { AgentEntry, AgentMail } from "./types.ts";

class Mail {
	/** Newest last. */
	list = $state.raw<AgentMail[]>([]);
	names = $state.raw<AgentEntry[]>([]);
	quiet = $state(false);
	error = $state<string | null>(null);
	ready = $state(false);
	/** The first read has ended, well or not. */
	asked = $state(false);
	/** The side of the agents view on show; the notice over a terminal opens the messages. */
	page = $state<"activity" | "messages">("activity");
	#listening = false;

	listen() {
		if (this.#listening) return;
		this.#listening = true;
		void listen<{ ev?: string; on?: boolean; event?: string; mail?: AgentMail }>("host://event", (e) => {
			// The switch was pressed somewhere else (another window, the CLI).
			if (e.payload.ev === "mail_quiet") return void (this.quiet = !!e.payload.on);
			if (e.payload.event !== "agent_mail" || !e.payload.mail) return;
			this.put(e.payload.mail);
		});
	}

	/** One message as it is now. */
	put(x: AgentMail) {
		const at = this.list.findIndex((y) => y.id === x.id);
		this.list = at < 0 ? [...this.list, x] : this.list.with(at, x);
		// A name not listed yet: an agent that just appeared.
		if (at < 0 && !this.names.some((n) => n.name === x.from || n.name === x.to)) void this.loadNames();
	}

	async load() {
		this.listen();
		try {
			const [list, quiet] = await Promise.all([
				invoke<AgentMail[]>("agent_mail"),
				invoke<boolean>("agent_quiet"),
				this.loadNames(),
			]);
			this.list = dedupeBy(list, (x) => x.id);
			this.quiet = quiet;
			this.error = null;
			this.ready = true;
		} catch (e) {
			this.error = errText(e);
		} finally {
			this.asked = true;
		}
	}

	async loadNames() {
		this.names = dedupeBy(await invoke<AgentEntry[]>("agent_names"), (a) => a.name);
	}

	async setQuiet(on: boolean) {
		await invoke("agent_quiet_set", { on });
		this.quiet = on;
	}
}

export const mail = new Mail();
