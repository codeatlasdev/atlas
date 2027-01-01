/**
 * Owns: paths in what an agent wrote that open the file. Only a path of the worktree's own list becomes a link, so a
 * made-up one stays plain text; `path:12` opens at the line. The DOM is the renderer's: nothing here makes markup of text.
 */
import { getContext, setContext } from "svelte";
import { isAbsolute, isShare } from "./files.ts";

export interface ChatFiles {
	/** The worktree's files, relative to its root. */
	list: () => readonly string[];
	/** The worktree's folder, for a path written whole. */
	root?: (() => string | undefined) | undefined;
	open: (path: string, line?: number) => void;
	/** Opens a whole path, of any folder. */
	openAny?: ((path: string) => void) | undefined;
	/** Whether this app can look at a whole path: it is of the computer the conversation runs on. */
	reads?: ((path: string) => boolean) | undefined;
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
			rest.replaceWith(linkTo(path, all, () => files.open(path, line)));
		}
	}
}

function linkTo(path: string, words: string, open: () => void): HTMLAnchorElement {
	const link = document.createElement("a");
	link.dataset.path = path;
	link.tabIndex = 0;
	link.setAttribute("role", "link");
	link.textContent = words;
	link.onclick = open;
	link.onkeydown = (e) => e.key === "Enter" && open();
	return link;
}

/** A path the agent wrote that may be looked at: whole, of this computer, and never of a network share. */
const readable = (path: string, files: ChatFiles) =>
	isAbsolute(path) && !isShare(path) && (files.reads?.(path) ?? false);

/** At most this many files are asked about per message. */
const ASKED = 24;

/** Links the code spans that are nothing but the whole path of a file in another folder, once it is known to be there. */
export async function linkOutside(
	node: HTMLElement,
	files: ChatFiles,
	exists: (path: string) => Promise<boolean>,
): Promise<void> {
	const spans = [...node.querySelectorAll<HTMLElement>("code")]
		.filter((c) => !c.closest("a, pre, button") && !c.firstElementChild && readable(c.textContent, files))
		.slice(0, ASKED);
	await Promise.all(
		spans.map(async (code) => {
			const path = code.textContent;
			if ((await exists(path)) && code.isConnected && !code.firstElementChild)
				code.replaceChildren(linkTo(path, path, () => files.openAny?.(path)));
		}),
	);
}

function imagePath(href: string, root: string | undefined): string | undefined {
	try {
		const path = decodeURIComponent(href.replace(/^file:\/\/(?=\/)/i, "").replace(/^\/([a-z]:)/i, "$1"));
		if (isAbsolute(path)) return path;
		return root && `${root.replace(/[\\/]+$/, "")}/${path.replace(/^\.\//, "")}`;
	} catch {
		return undefined;
	}
}

/** Draws the pictures on disk a message shows. One that cannot be read keeps its words. */
export async function drawImages(
	node: HTMLElement,
	files: ChatFiles,
	urlOf: (path: string) => Promise<string | undefined>,
): Promise<void> {
	const spots = [...node.querySelectorAll<HTMLElement>("[data-image]")].slice(0, ASKED);
	await Promise.all(
		spots.map(async (spot) => {
			const path = imagePath(spot.dataset.image!, files.root?.());
			if (!path || !readable(path, files)) return;
			const url = await urlOf(path);
			if (!url || !spot.isConnected) return;
			const picture = document.createElement("button");
			picture.type = "button";
			picture.className = "reply-image";
			picture.title = path;
			const img = document.createElement("img");
			img.src = url;
			img.alt = spot.textContent;
			picture.append(img);
			picture.onclick = () => files.openAny?.(path);
			spot.replaceWith(picture);
		}),
	);
}
