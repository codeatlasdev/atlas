/** What `chat_open` answers of a conversation. */
import type { Aside } from "./aside.ts";
import type { WireMessage } from "./outbox.ts";
import type { Ask, Capabilities, Options } from "./thread.ts";

export interface View {
	conversation: string;
	agent: string;
	cwd: string;
	session_id?: string | null;
	running: boolean;
	released: boolean;
	capabilities: Capabilities;
	options: Options;
	queue: { items: WireMessage[]; paused: boolean; steering?: string[] };
	draft: WireMessage | null;
	asks: Ask[];
	/** An older hostd has none. */
	asides?: Aside[];
	profile?: Profile;
	/** `chat:<conversation>` of the one that started it. */
	parent?: string;
}

/** The name, look and instructions the person gave this agent, whatever engine it runs. */
export interface Profile {
	name?: string;
	look?: unknown;
	instructions?: string;
}
