/**
 * Owns: the files a message points at by their place on disk. On the wire each is a line of its own after the words,
 * `@/path` or `@"/path with spaces"`, which every engine reads; on screen it is a chip with the file's name. Pure.
 */
import { baseName, dirOf } from "#lib/openPath.ts";

/** A whole path: `/a`, `C:\a` or `\\server\a`. */
export const isAbsolute = (path: string) => /^(?:\/|[a-z]:[\\/]|\\\\)/i.test(path);
/** A path of a network share. What an agent wrote never makes the app reach for one: Windows would sign in to it. */
export const isShare = (path: string) => /^[\\/]{2}/.test(path);

export function fileMark(path: string): string {
	return /[\s"']/.test(path) ? `@"${path.replaceAll('"', '\\"')}"` : `@${path}`;
}

function markedPath(line: string): string | undefined {
	const [, quoted, bare] = /^@(?:"((?:\\"|[^"])+)"|([^\s"']+))$/.exec(line.trim()) ?? [];
	const path = quoted?.replaceAll('\\"', '"') ?? bare;
	return path && isAbsolute(path) ? path : undefined;
}

/** The words with the files after them, as they are sent and kept. */
export function withFiles(text: string, files: readonly string[]): string {
	if (!files.length) return text;
	return [text.trimEnd(), files.map(fileMark).join("\n")].filter(Boolean).join("\n\n");
}

/** The words and the files of a message, apart: the inverse of `withFiles`. */
export function cutFiles(text: string): { text: string; files: string[] } {
	const lines = text.split("\n");
	const files: string[] = [];
	for (let path; lines.length && (path = markedPath(lines.at(-1)!)); lines.pop()) files.unshift(path);
	return files.length ? { text: lines.join("\n").trimEnd(), files } : { text, files };
}

/** What a chip says: the name, and the folder it is in when two share one. */
export function chips(files: readonly string[]): { path: string; name: string; folder?: string }[] {
	return files.map((path) => {
		const name = baseName(path);
		const twin = files.some((other) => other !== path && baseName(other) === name);
		return { path, name, ...(twin ? { folder: baseName(dirOf(path)) } : {}) };
	});
}

/** The words of a message for a title: never a path, the first file's name when there is nothing else. */
export function titleOf(message: string): string {
	const { text, files } = cutFiles(message);
	return text.trim().split("\n")[0] || (files[0] ? baseName(files[0]) : "");
}

/** The paths of a pasted text that is nothing but paths, one per line, as a terminal, a file manager or a shell writes them. */
export function pastedPaths(text: string): string[] {
	const lines = text.split(/\r?\n/).filter((l) => l.trim());
	const paths = lines.map((line) => {
		let path = line.trim().replace(/^(["'])(.*)\1$/, "$2");
		if (/^file:\/\//i.test(path)) {
			try {
				path = decodeURIComponent(new URL(path).pathname).replace(/^\/([a-z]:)/i, "$1");
			} catch {
				return "";
			}
		} else if (path.startsWith("/")) path = path.replace(/\\(.)/g, "$1");
		// `/compact` is a command, not a file.
		return isAbsolute(path) && /[\\/].*[\\/]/.test(path) ? path : "";
	});
	return paths.every(Boolean) ? paths : [];
}
