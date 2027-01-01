/**
 * The folders of a project's chats and crewmates. hostd keeps them (`project_folder_*`, cap `folders`), so the phone
 * and `atlas folder` see the same ones; this reads them again on every change it hears of.
 */
import { listen } from "@tauri-apps/api/event";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import { invokeHost } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { promptDialog } from "#lib/stores/ask.svelte.ts";

export interface Folder {
	id: string;
	name: string;
	color?: string;
	icon?: string;
	collapsed: boolean;
	items: string[];
}

export const chatItem = (conversation: string) => `chat:${conversation}`;
export const crewItem = (hostKey: string, id: string) => `crewmate:${hostKey || "local"}/${id}`;

/** A `project_folder_list` reply; what is not a folder is skipped. */
export function parseFolders(reply: unknown): Folder[] {
	const list = (reply as { folders?: unknown } | null)?.folders;
	if (!Array.isArray(list)) return [];
	const folders = list.flatMap((f: Record<string, unknown>): Folder[] =>
		typeof f?.id === "string" && typeof f.name === "string"
			? [
					{
						id: f.id,
						name: f.name,
						...(typeof f.color === "string" ? { color: f.color } : {}),
						...(typeof f.icon === "string" ? { icon: f.icon } : {}),
						collapsed: f.collapsed === true,
						items: Array.isArray(f.items) ? f.items.filter((i) => typeof i === "string") : [],
					},
				]
			: [],
	);
	return dedupeBy(folders, (f) => f.id);
}

/** What a refusal of hostd says to the person. */
function words(error: unknown): string {
	switch ((error as { code?: string } | null)?.code) {
		case "folder.name_taken":
			return m.folders_err_taken();
		case "folder.bad_name":
			return m.folders_err_name();
		case "folder.limit":
			return m.folders_err_limit();
		case "folder.unreadable":
			return m.folders_err_unreadable();
		default:
			return errText(error);
	}
}

/** The folders as last seen: drawn before hostd answers, so that no row moves under the pointer on a start. */
const SEEN = "atlas.folders.seen";

function seen(): Record<string, Folder[]> {
	try {
		return JSON.parse(globalThis.localStorage?.getItem(SEEN) ?? "{}");
	} catch {
		return {};
	}
}

class Folders {
	#by = $state<Record<string, Folder[]>>({});
	/** Read at the first draw, not when the module loads. */
	#seen: Record<string, Folder[]> | undefined;
	/** Whether this computer's hostd has folders; false until it has said so. */
	supported = $state(false);
	#listening = false;

	of(root: string): Folder[] {
		return this.#by[root] ?? (this.#seen ??= seen())[root] ?? [];
	}

	/** The folder of `root` that holds `item`. */
	holding(root: string, item: string): Folder | undefined {
		return this.of(root).find((f) => f.items.includes(item));
	}

	async load(root: string): Promise<void> {
		this.#listen();
		if (!this.supported) {
			const info = await invokeHost<{ caps?: string[] }>("info").catch(() => null);
			this.supported = !!info?.caps?.includes("folders");
			if (!this.supported) return;
		}
		const reply = await invokeHost("project_folder_list", { project: root }).catch((e) => {
			// An outage has its own notice; a file that cannot be read is the person's to hear of.
			if ((e as { code?: string } | null)?.code === "folder.unreadable") toast.error(words(e));
			return null;
		});
		if (reply) this.remember(root, parseFolders(reply));
	}

	remember(root: string, list: Folder[]): void {
		this.#by[root] = list;
		globalThis.localStorage?.setItem(SEEN, JSON.stringify({ ...(this.#seen ??= seen()), ...this.#by }));
	}

	#listen(): void {
		if (this.#listening) return;
		this.#listening = true;
		const again = () => {
			for (const root of Object.keys(this.#by)) void this.load(root);
		};
		void listen<{ ev: string }>("host://event", (e) => {
			if (e.payload.ev === "folders_changed") again();
		});
		void listen("host://reconnected", () => {
			this.supported = false;
			again();
		});
	}

	/** One command, then what hostd has now; `null` when it was refused, which is said. */
	async #do<T = unknown>(root: string, cmd: string, args: Record<string, unknown>): Promise<T | null> {
		try {
			return await invokeHost<T>(cmd, args);
		} catch (e) {
			toast.error(words(e));
			return null;
		} finally {
			await this.load(root);
		}
	}

	/** Ask for a name and make a folder, with `item` in it. */
	async create(root: string, item?: string): Promise<void> {
		const name = await promptDialog(m.folders_new_title(), {
			placeholder: m.folders_name(),
			confirmLabel: m.folders_create(),
		});
		if (name?.trim())
			await this.#do(root, "project_folder_create", { project: root, name, items: item ? [item] : [] });
	}

	async rename(root: string, folder: Folder): Promise<void> {
		const name = await promptDialog(m.folders_rename_title(), {
			value: folder.name,
			confirmLabel: m.common_action_rename(),
		});
		if (name?.trim()) await this.#do(root, "project_folder_update", { id: folder.id, name });
	}

	update(
		root: string,
		id: string,
		change: Partial<Record<"color" | "icon", string>> & { position?: number },
	) {
		return this.#do(root, "project_folder_update", { id, ...change });
	}

	toggle(root: string, folder: Folder) {
		// On screen at once: the row answers the press before hostd does.
		this.#by[root] = this.of(root).map((f) => (f.id === folder.id ? { ...f, collapsed: !f.collapsed } : f));
		return this.#do(root, "project_folder_update", { id: folder.id, collapsed: !folder.collapsed });
	}

	put(root: string, item: string, folder: string | null) {
		return this.#do(root, "project_folder_put", { item, folder });
	}

	/** Delete, with Undo: what was in it goes back to the list. */
	async remove(root: string, folder: Folder): Promise<void> {
		const gone = await this.#do<Record<string, unknown>>(root, "project_folder_delete", { id: folder.id });
		if (!gone) return;
		toast.info(m.folders_deleted({ name: folder.name }), {
			action: {
				label: m.common_action_undo(),
				onClick: () => void this.#do(root, "project_folder_restore", gone),
			},
		});
	}
}

export const folders = new Folders();
