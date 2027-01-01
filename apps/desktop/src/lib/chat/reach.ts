/**
 * Owns: how the message box and the thread reach files on disk: what the clipboard and the open panel name, the bytes of
 * a picture, and whether a path is there.
 */
import { invoke } from "@tauri-apps/api/core";
import { b64bytes } from "#lib/b64.ts";
import { sniff } from "#lib/crew/attachments.ts";
import { host, hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { baseName } from "#lib/openPath.ts";

/** The most hostd keeps of one picture (`chat/pictures.rs`); a larger one is linked as any other file. */
const PICTURE_MAX = 20 * 1024 * 1024;
const PIECE = 2 * 1024 * 1024;

const strings = (v: unknown): string[] =>
	Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
/** The files copied in the file manager; none for text or a copied picture. */
export const clipboardFiles = () => invoke("clipboard_files").then(strings, () => []);
export const pickFiles = () => invoke("pick_files").then(strings);

export const exists = (path: string) =>
	host.fsStat(path).then(
		() => true,
		() => false,
	);

async function readWhole(path: string, size: number, type: string): Promise<File> {
	const parts: BlobPart[] = [];
	for (let offset = 0; offset < size;) {
		const { data } = await hostCall<{ data: string }>("fs_read", { path, max: PIECE, offset });
		const bytes = b64bytes(data);
		// It was cut short meanwhile.
		if (!bytes.length) break;
		parts.push(bytes as Uint8Array<ArrayBuffer>);
		offset += bytes.length;
	}
	return new File(parts, baseName(path), { type });
}

/** The file at `path` with its contents. Throws, in words, when it is none (a folder) or is over `max` bytes: that is never read. */
export async function fileAt(path: string, max: number): Promise<File> {
	const stat = await host.fsStat(path);
	if (stat.kind !== "file") throw new Error(m.chat_wire_bad_file());
	if (stat.size > max)
		throw new Error(m.chat_file_too_big({ name: baseName(path), mb: Math.floor(max / (1024 * 1024)) }));
	return readWhole(path, stat.size, "");
}

/** The picture at `path`, by its bytes and not its name; `undefined` for anything else. */
export async function pictureAt(path: string): Promise<File | undefined> {
	try {
		const stat = await host.fsStat(path);
		if (stat.kind !== "file" || stat.size > PICTURE_MAX) return;
		const type = sniff(b64bytes((await host.fsRead(path, 16)).data));
		return type ? await readWhole(path, stat.size, type) : undefined;
	} catch {
		// Not readable: it is linked, and whoever opens it says why.
	}
}

const SHOWN = 40;
/** Object URLs of the pictures shown in replies, the last ones used at the end. */
const urls = new Map<string, { mtime: number; url: string }>();

/** A URL of the picture at `path` as it is now; `undefined` when there is none to show. */
export async function pictureUrl(path: string): Promise<string | undefined> {
	const mtime = await host.fsStat(path).then(
		(s) => s.mtime,
		() => undefined,
	);
	if (mtime === undefined) return;
	const held = urls.get(path);
	if (held?.mtime === mtime) {
		urls.delete(path);
		urls.set(path, held);
		return held.url;
	}
	const file = await pictureAt(path);
	if (!file) return;
	const url = URL.createObjectURL(file);
	urls.delete(path);
	urls.set(path, { mtime, url });
	for (const [old, { url }] of urls) {
		if (urls.size <= SHOWN) break;
		urls.delete(old);
		URL.revokeObjectURL(url);
	}
	return url;
}
