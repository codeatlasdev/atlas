/**
 * The one name of an open tab: the sidebar, the tab strip, the path in the header, the switcher and Cmd+K all say this,
 * so a person finds in one the row seen in another.
 */
import { agents } from "./agents.svelte.ts";
import { tabLabel } from "./tabLabel.ts";
import { ws, type Tab } from "./workspace.svelte.ts";

/** What an agent writes in the terminal's title before the name of its session: its sign, a spinner, an icon. */
const SIGNS = /^(?:[\s:!>\u03c0\u2733\u2800-\u28ff\ue000-\uf8ff]|[\u{f0000}-\u{10ffff}])+/u;

/** The session's name in a terminal title. */
export const sessionName = (title: string): string => title.replace(SIGNS, "").trim();

const last = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1);

/**
 * A title without the folder the tab is of, which its row already says: nothing when it is only that (`/p/t/shop`, as
 * fish and omp write it), the command when one runs there (`vim /p/t/shop`).
 */
export function withoutFolder(title: string, paths: (string | undefined)[]): string {
	const [, command = "", folder] = /^([\w.-]+ )?((?:~|[\\/]|[A-Za-z]:[\\/]).*)$/.exec(title) ?? [];
	const known = folder && paths.some((path) => path && last(folder) === last(path));
	return known ? command.trim() : title;
}

/** Markdown as one plain line: a list has no room for its marks. */
export const plain = (text: string): string =>
	text
		.replace(/```[^\n]*|[`*]+/g, "")
		.replace(/^\s*(?:#+|>|-)\s+/gm, "")
		.replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
		.replace(/\s+/g, " ")
		.trim()
		.slice(0, 200);

/** The person's name for the tab, else the session's, the terminal's title, what it was asked, or the agent's name. */
export function tabName(tab: Tab): string {
	const at = tab.agent ? agents.place(tab).worktreeId : undefined;
	const paths = [ws.worktree(at)?.path, ws.worktree(tab.worktreeId)?.path];
	const own = withoutFolder(sessionName((tab.pty && ws.titles[tab.pty]) || ""), paths);
	if (!tab.agent) return tabLabel(tab, own);
	const st = agents.status[tab.id];
	const title = st?.title || (own === tab.agent ? "" : own) || plain(st?.prompt || "").slice(0, 60);
	// A terminal somebody typed an agent into is called "Terminal": that is not the agent's name.
	return tabLabel(tab.typed && !tab.customLabel ? { ...tab, label: tab.agent } : tab, title);
}
