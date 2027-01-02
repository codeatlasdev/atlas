/** Which rows of the sidebar a project keeps besides its open tabs: closed is a state of a row, not its end. */
import { chatItem } from "#lib/folders/folders.svelte.ts";
import type { OpenRow } from "#lib/stores/openAgents.ts";
import type { KeptChat } from "./chats.svelte.ts";

/** An open conversation or terminal, or a chat whose tab is closed. */
export type Entry = { key: string; open: OpenRow } | { key: string; closed: KeptChat };

/** The rows of `items`, in their order: the open tab of each, else what hostd has of it; unknown ones have no row. */
export function entriesOf(
	items: readonly string[],
	rows: readonly OpenRow[],
	chat: (conversation: string) => KeptChat | undefined,
): Entry[] {
	const open = new Map(rows.flatMap((r) => (r.tab.conversation ? [[chatItem(r.tab.conversation), r]] : [])));
	return items.flatMap((item): Entry[] => {
		const row = open.get(item);
		if (row) return [{ key: item, open: row }];
		if (!item.startsWith("chat:")) return [];
		const closed = chat(item.slice("chat:".length));
		return closed ? [{ key: item, closed }] : [];
	});
}

/** Chats with no tab whose turn runs or waits in one of `folders`: they stay in sight until they rest. */
export function runningClosed(
	list: readonly KeptChat[],
	rows: readonly OpenRow[],
	listed: ReadonlySet<string>,
	folders: ReadonlySet<string>,
): KeptChat[] {
	const open = new Set(rows.map((r) => r.tab.conversation));
	return list.filter(
		(c) =>
			(c.state === "working" || c.state === "waiting") &&
			folders.has(c.cwd) &&
			!open.has(c.conversation) &&
			!listed.has(chatItem(c.conversation)),
	);
}
