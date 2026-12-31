/**
 * Owns: what `/` offers in a project chat: the engine's own list, read again whenever it is another one, and the words of
 * Atlas, which do the same in every engine.
 */
import type { Command, Own } from "#lib/chat/menu.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import { m } from "#lib/i18n/m.ts";

/** What a command does, for an engine that takes it and does not say so (codex). */
const SAID: Record<string, () => string> = {
	compact: () => m.chat_menu_compact(),
	review: () => m.chat_menu_review(),
};

/** An MCP server of the engine, and how it stands where the engine says. */
export interface Server {
	name: string;
	state?: "on" | "starting" | "sign_in" | "failed" | "off";
	why?: string;
	tools?: number;
}

/** hostd's answer to `chat_commands`. */
export interface Menu {
	commands: Command[];
	/** An older hostd says none. */
	servers?: Server[];
	here: boolean;
}

export class ChatMenu {
	commands = $state.raw<Command[]>([]);
	servers = $state.raw<Server[]>([]);
	/** The engine has not said them in this folder yet: the folder's own are missing. */
	partial = $state(false);
	#asked = 0;

	async read(ask: () => Promise<Menu>): Promise<void> {
		const mine = ++this.#asked;
		// Another computer's hostd may be older than the question: the box then has Atlas's own words only.
		const r = await ask().catch((): Menu => ({ commands: [], here: true }));
		if (mine !== this.#asked) return;
		this.partial = !r.here;
		this.servers = r.servers ?? [];
		this.commands = dedupeBy(r.commands, (c) => `${c.kind}:${c.name}`).map((c) => {
			const said = !c.description && !c.from ? SAID[c.name]?.() : undefined;
			return said ? { ...c, description: said } : c;
		});
	}
}

export interface Doing {
	/** Nothing was said here yet. */
	empty: boolean;
	working: boolean;
	fresh: () => void;
	sessions: () => void;
	terminal?: (() => void) | undefined;
	stop: () => void;
	/** Ask beside the turn; none: this engine cannot. */
	aside?: ((question: string) => void) | undefined;
	engine: string;
}

export function ownCommands(d: Doing): Own[] {
	return [
		{
			name: "btw",
			aliases: ["side"],
			description: m.chat_menu_own_aside(),
			hint: m.chat_menu_own_aside_hint(),
			says: m.chat_aside_enter(),
			...(d.aside ? { run: d.aside } : { off: m.chat_menu_own_aside_off({ engine: d.engine }) }),
		},
		{
			name: "new",
			aliases: ["clear"],
			description: m.chat_menu_own_new(),
			...(d.empty ? { off: m.chat_menu_own_new_off() } : { run: d.fresh }),
		},
		{ name: "sessions", aliases: ["resume"], description: m.chat_menu_own_sessions(), run: d.sessions },
		...(d.terminal ? [{ name: "terminal", description: m.chat_menu_own_terminal(), run: d.terminal }] : []),
		d.working
			? { name: "stop", description: m.chat_menu_own_stop(), run: d.stop }
			: { name: "stop", description: m.chat_menu_own_stop(), off: m.chat_menu_own_stop_off() },
	];
}
