/**
 * The channels of a project: one conversation of the person with several agents. hostd keeps them and their threads
 * (`channel_*`, cap `channels`); this reads them again on every change it hears of.
 */
import { listen } from "@tauri-apps/api/event";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import { invokeHost } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { confirmDialog, promptDialog } from "#lib/stores/ask.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import type { Member } from "./route.ts";

export interface Line {
	seq: number;
	at: number;
	/** `person`, a member's `item`, or `atlas` for a note. */
	who: string;
	name?: string;
	text?: string;
	to?: string[];
	note?: string;
	why?: string;
}

export interface Channel {
	id: string;
	name: string;
	members: Member[];
	last: string[];
	waiting: number;
	/** The member that made it; absent: the person did. */
	by?: string;
	lines?: Line[];
}

/** One of each: a list said twice is drawn once. */
export const parseChannel = (c: Channel): Channel => ({
	...c,
	members: dedupeBy(c.members ?? [], (x) => x.item),
	...(c.lines ? { lines: dedupeBy(c.lines, (l) => l.seq) } : {}),
});

export const channelError = (error: unknown): string => {
	switch ((error as { code?: string } | null)?.code) {
		case "channel.bad_name":
			return m.channels_err_name();
		case "channel.bad_member":
			return m.channels_err_member();
		case "channel.limit":
			return m.channels_err_limit();
		case "channel.empty_message":
			return m.channels_err_long();
		case "channel.not_found":
			return m.channels_err_gone();
		default:
			return errText(error);
	}
};

/** The list as last seen: drawn before hostd answers, so that no row moves under the pointer on a start. */
const SEEN = "atlas.channels.seen";

function seen(): Record<string, Channel[]> {
	try {
		return JSON.parse(globalThis.localStorage?.getItem(SEEN) ?? "{}");
	} catch {
		return {};
	}
}

class Channels {
	supported = $state(false);
	#by = $state<Record<string, Channel[]>>({});
	/** Read at the first draw, not when the module loads. */
	#seen: Record<string, Channel[]> | undefined;
	/** The channel on screen. */
	selected = $state<string | null>(null);
	/** It, with its lines; null while it is first read. */
	open = $state<Channel | null>(null);
	/** Why it could not be read. */
	failed = $state<string | null>(null);
	/** Asked for: who is in it and what it is called. With `id` it is that channel, and who is in it changes. */
	creating = $state<{
		project: string;
		items: string[];
		name: string;
		id?: string;
		/** Who is in it now: one whose chat is closed is still listed. */
		members?: Member[];
	} | null>(null);
	#listening = false;
	#reads = 0;

	of(root: string): Channel[] {
		return this.#by[root] ?? (this.#seen ??= seen())[root] ?? [];
	}

	async load(root: string): Promise<void> {
		this.#listen();
		if (!this.supported) {
			const info = await invokeHost<{ caps?: string[] }>("info").catch(() => null);
			this.supported = !!info?.caps?.includes("channels");
			if (!this.supported) return;
		}
		const reply = await invokeHost<{ channels: Channel[] }>("channel_list", { project: root }).catch(
			() => null,
		);
		if (reply?.channels) this.remember(root, reply.channels);
	}

	remember(root: string, list: Channel[]): void {
		this.#by[root] = dedupeBy(list, (c) => c.id).map(parseChannel);
		globalThis.localStorage?.setItem(SEEN, JSON.stringify({ ...(this.#seen ??= seen()), ...this.#by }));
	}

	show(id: string): void {
		if (this.selected !== id) this.open = null;
		this.selected = id;
		this.failed = null;
		ws.view = "channel";
		this.#listen();
		void this.refresh();
	}

	/** Read the one on screen again; an older answer never replaces a newer one. */
	async refresh(): Promise<void> {
		const id = this.selected;
		if (!id) return;
		const mine = ++this.#reads;
		try {
			const read = await invokeHost<Channel>("channel_get", { id });
			if (mine !== this.#reads || id !== this.selected) return;
			this.open = parseChannel(read);
			this.failed = null;
		} catch (e) {
			if (mine === this.#reads) this.failed = channelError(e);
		}
	}

	#listen(): void {
		if (this.#listening) return;
		this.#listening = true;
		const again = (id?: string) => {
			for (const root of Object.keys(this.#by)) void this.load(root);
			if (!id || id === this.selected) void this.refresh();
		};
		void listen<{ ev: string; id?: string }>("host://event", (e) => {
			if (e.payload.ev === "channel_changed") again(e.payload.id);
		});
		void listen("host://reconnected", () => {
			this.supported = false;
			again();
		});
	}

	/** A rejection keeps the words in the box. */
	async send(id: string, text: string): Promise<void> {
		try {
			await invokeHost("channel_send", { id, client_id: crypto.randomUUID(), text });
		} catch (e) {
			toast.error(channelError(e));
			throw e;
		}
		await this.refresh();
	}

	async stop(id: string, member?: string): Promise<void> {
		await invokeHost("channel_stop", { id, member: member ?? null }).catch((e) =>
			toast.error(channelError(e)),
		);
		await this.refresh();
	}

	/** Ask for a name and who is in it; `items` are ticked already. */
	create(project: string, items: string[] = [], name = ""): void {
		this.creating = { project, items, name };
	}

	/** Change who is in `c`. */
	edit(project: string, c: Channel): void {
		this.creating = {
			project,
			items: c.members.map((x) => x.item),
			name: c.name,
			id: c.id,
			members: c.members,
		};
	}

	async change(project: string, id: string, name: string, members: string[]): Promise<boolean> {
		try {
			await invokeHost("channel_update", { id, name, members });
			await this.load(project);
			await this.refresh();
			return true;
		} catch (e) {
			toast.error(channelError(e));
			return false;
		}
	}

	async make(project: string, name: string, members: string[]): Promise<boolean> {
		try {
			const made = await invokeHost<Channel>("channel_create", { project, name, members });
			await this.load(project);
			this.show(made.id);
			return true;
		} catch (e) {
			toast.error(channelError(e));
			return false;
		}
	}

	async rename(root: string, c: Channel): Promise<void> {
		const name = await promptDialog(m.channels_rename_title(), {
			value: c.name,
			confirmLabel: m.common_action_rename(),
		});
		if (!name?.trim()) return;
		await invokeHost("channel_update", { id: c.id, name }).catch((e) => toast.error(channelError(e)));
		await this.load(root);
	}

	async remove(root: string, c: Channel): Promise<void> {
		const yes = await confirmDialog(m.channels_delete_title({ name: c.name }), {
			description: m.channels_delete_description(),
			confirmLabel: m.channels_delete(),
			destructive: true,
		});
		if (!yes) return;
		await invokeHost("channel_delete", { id: c.id }).catch((e) => toast.error(channelError(e)));
		if (this.selected === c.id) {
			this.selected = null;
			this.open = null;
			ws.view = "worktree";
		}
		await this.load(root);
	}
}

export const channels = new Channels();
