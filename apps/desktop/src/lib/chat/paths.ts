/**
 * Owns: paths in what an agent wrote that open the file. Only a path of the worktree's own list becomes a link, so a
 * made-up one stays plain text; `path:12` opens at the line. The DOM is the renderer's: nothing here makes markup of text.
 */
import { getContext, setContext } from "svelte";

export interface ChatFiles {
	/** The worktree's files, relative to its root. */
	list: () => readonly string[];
	/** The worktree's folder, for a path written whole. */
	root?: (() => string | undefined) | undefined;
	open: (path: string, line?: number) => void;
}

const KEY = Symbol("chat-files");
export const provideFiles = (files: ChatFiles) => setContext(KEY, files);
export const useFiles = () => getContext<ChatFiles | undefined>(KEY);

/** A run of path characters, then an optional `:line` and `:column`. */
const CANDIDATE = /([\w.@+~/-]+[\w@+~-])(?::(\d+)(?::\d+)?)?/g;

const sets = new WeakMap<readonly string[], Set<string>>();

export function linkPaths(node: HTMLElement, files: ChatFiles): void {
	const list = files.list();
	if (!list.length) return;
	let known = sets.get(list);
	if (!known) sets.set(list, (known = new Set(list)));
	const root = files.root?.()?.replace(/\/+$/, "");
	const resolve = (written: string) => {
		const path =
			root && written.startsWith(`${root}/`) ? written.slice(root.length + 1) : written.replace(/^\.\//, "");
		return known.has(path) ? path : undefined;
	};
	const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
	const texts: Text[] = [];
	for (let n = walker.nextNode(); n; n = walker.nextNode())
		if (!(n as Text).parentElement!.closest("a, pre, button")) texts.push(n as Text);
	for (const text of texts) {
		const found = [...text.data.matchAll(CANDIDATE)].flatMap((hit) => {
			const [all, written, line] = hit;
			// A bare word is a word: a link needs a folder, an extension or a line.
			if (!/[./]/.test(written!) && !line) return [];
			const path = resolve(written!);
			return path ? [{ at: hit.index, all, path, line: line ? Number(line) : undefined }] : [];
		});
		// From the end, so the earlier offsets still hold.
		for (const { at, all, path, line } of found.reverse()) {
			const rest = text.splitText(at);
			rest.splitText(all.length);
			const link = document.createElement("a");
			link.dataset.path = path;
			link.tabIndex = 0;
			link.setAttribute("role", "link");
			link.textContent = all;
			link.onclick = () => files.open(path, line);
			link.onkeydown = (e) => e.key === "Enter" && files.open(path, line);
			rest.replaceWith(link);
		}
	}
}
