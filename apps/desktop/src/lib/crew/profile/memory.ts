/**
 * Owns: reading a crewmate's memory file (free Markdown it writes for itself) as the list of things it has learned,
 * and writing an edit of one item back without touching the rest. An item is a non-empty line that is not a heading;
 * its list marker and indent belong to the line, not to the text the person edits. Pure: no Svelte, no stores.
 */
export interface MemoryItem {
	/** Index of its line in the memory text (the handle every edit takes). */
	line: number;
	text: string;
}

const MARKER = /^(\s*(?:[-*+•]\s+)?)(.*)$/;

const isItem = (line: string) => line.trim() !== "" && !/^\s*#/.test(line);

export function memoryItems(memory: string): MemoryItem[] {
	return memory.split("\n").flatMap((raw, line) => {
		if (!isItem(raw)) return [];
		const text = MARKER.exec(raw)![2].trimEnd();
		return text ? [{ line, text }] : [];
	});
}

/** The memory with item `line` rewritten to `text` (marker kept); an empty text removes the line. */
export function editMemoryItem(memory: string, line: number, text: string): string {
	const lines = memory.split("\n");
	if (!isItem(lines[line] ?? "")) return memory;
	const next = text.replace(/\s*\n\s*/g, " ").trim();
	if (!next) lines.splice(line, 1);
	else lines[line] = `${MARKER.exec(lines[line])![1]}${next}`;
	return lines.join("\n");
}

/** The memory with a new bullet at the end; blank text adds nothing. */
export function addMemoryItem(memory: string, text: string): string {
	const next = text.replace(/\s*\n\s*/g, " ").trim();
	if (!next) return memory;
	const body = memory.replace(/\s+$/, "");
	return `${body}${body ? "\n" : ""}- ${next}\n`;
}

/** The memory with the raw line `raw` (marker included) put back at index `line`, or at the end when the text got shorter. */
export function reinsertMemoryLine(memory: string, line: number, raw: string): string {
	const lines = memory.split("\n");
	lines.splice(Math.min(line, lines.length), 0, raw);
	return lines.join("\n");
}
