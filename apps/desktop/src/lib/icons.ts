import { createSubscriber } from "svelte/reactivity";

/** Mapping tables of material-icon-theme (the subset the resolver reads). */
interface IconManifest {
	file: string;
	folder: string;
	folderOpen: string;
	fileNames: Record<string, string>;
	fileExtensions: Record<string, string>;
	folderNames: Record<string, string>;
	folderNamesExpanded: Record<string, string>;
}

/**
 * Icon id for a file name: exact name, then the longest dotted suffix
 * (`foo.test.ts` tries `test.ts` before `ts`), then the default.
 */
export function resolveFile(m: IconManifest, name: string): string {
	const n = name.toLowerCase();
	const exact = m.fileNames[n];
	if (exact) return exact;
	for (let dot = n.indexOf("."); dot !== -1; dot = n.indexOf(".", dot + 1)) {
		const hit = m.fileExtensions[n.slice(dot + 1)];
		if (hit) return hit;
	}
	return m.file;
}

/** Icon id for a folder name, by open/closed state. */
export function resolveFolder(m: IconManifest, name: string, open: boolean): string {
	const n = name.toLowerCase();
	return (open ? m.folderNamesExpanded[n] : m.folderNames[n]) ?? (open ? m.folderOpen : m.folder);
}

type IconTable = IconManifest & { svgs: Record<string, string> };

/**
 * Inline SVG markup (16x16 viewBox, for `{@html}`; inline avoids img-src/CSP concerns) from a table that arrives
 * later: "" until then, and whatever read it in markup or a derived is drawn again when it does.
 */
export function iconSet(load: () => Promise<IconTable>) {
	let table: IconTable | undefined;
	let changed = () => {};
	const subscribe = createSubscriber((update) => void (changed = update));
	const ready = load().then((t) => {
		table = t;
		changed();
	});
	const svg = (id: (t: IconTable) => string) => {
		subscribe();
		return table ? table.svgs[id(table)] : "";
	};
	return {
		ready,
		file: (name: string) => svg((t) => resolveFile(t, name)),
		folder: (name: string, open: boolean) => svg((t) => resolveFolder(t, name, open)),
	};
}

// 1.3 MB of SVG: its own chunk, asked for as soon as this module runs, so it is there before the first file listing.
const icons = iconSet(() => import("./icon-data/icons.json").then((m) => m.default));
export const iconsReady = icons.ready;
export const fileIcon = icons.file;
export const folderIcon = icons.folder;
