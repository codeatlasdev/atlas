interface Loc {
	file?: string;
	line?: number;
	parent?: Loc | null;
}

/**
 * The line of this repository that put the element there, from what Svelte's development build remembers: the element
 * itself, or for one drawn inside the kit, the `<Button>` or `<Checkbox>` that asked for it.
 */
export function source(el: Element | null): string {
	for (; el; el = el.parentElement) {
		const meta = (el as Element & { __svelte_meta?: { loc: Loc; parent?: Loc | null } }).__svelte_meta;
		for (let at: Loc | null | undefined = meta && { ...meta.loc, parent: meta.parent }; at; at = at.parent)
			if (at.file && !at.file.includes("node_modules") && !at.file.includes("gallery/"))
				return `${at.file}:${at.line}`;
	}
	return "";
}
