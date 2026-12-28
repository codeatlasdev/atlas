/**
 * Owns: paths read from the conversation's folder. A file or search subject under it loses the folder, and the whole one
 * stays one step away (`full`); commands are never rewritten. Pure, and an item is derived once.
 */
import type { Item } from "./model.ts";
import { categoryOf } from "./tools.ts";

export function shortPath(path: string, folder: string | undefined): string {
	const root = folder?.replace(/[\\/]+$/, "");
	if (!root || !path.startsWith(root)) return path;
	const rest = path.slice(root.length);
	return /^[\\/]./.test(rest) ? rest.slice(1) : path;
}

const made = new WeakMap<Item, { folder: string; out: Item }>();

function shortened(item: Item, folder: string): Item {
	if (item.kind === "picture") {
		const { target } = item.picture;
		const short = target && shortPath(target, folder);
		return short === target ? item : { ...item, picture: { ...item.picture, target: short! } };
	}
	if (item.kind !== "tool") return item;
	const category = categoryOf(item.tool, item.verb);
	const subject = category === "read" || category === "edit" || category === "search";
	const summary = subject && item.summary ? shortPath(item.summary, folder) : item.summary;
	const object = subject && item.object ? shortPath(item.object, folder) : item.object;
	const files = item.files.map((f) => ({ ...f, path: shortPath(f.path, folder) }));
	const changed = summary !== item.summary || object !== item.object;
	if (!changed && files.every((f, i) => f.path === item.files[i]!.path)) return item;
	return {
		...item,
		files,
		...(summary ? { summary } : {}),
		...(object ? { object } : {}),
		...(changed ? { full: (item.object ?? item.summary)! } : {}),
	};
}

export function inFolder(items: readonly Item[], folder: string | undefined): readonly Item[] {
	if (!folder) return items;
	return items.map((item) => {
		let held = made.get(item);
		if (held?.folder !== folder) made.set(item, (held = { folder, out: shortened(item, folder) }));
		return held.out;
	});
}
