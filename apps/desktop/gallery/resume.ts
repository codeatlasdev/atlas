/**
 * What `ui:check --resume` may leave out: a scene that passed on the same bytes. The key is the built page (every scene, the
 * app's code and texts) and the checker's own files, so any change to one of them judges every scene again.
 */
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const record = (out: string, scene: string) => join(out, scene, "passed");

/** One key for all the files under `dirs`: their paths and their bytes. */
export function pageKey(dirs: string[]): string {
	const hash = createHash("sha256");
	for (const dir of dirs) {
		const files = readdirSync(dir, { recursive: true, withFileTypes: true }).filter((f) => f.isFile());
		for (const path of files.map((f) => join(f.parentPath, f.name)).sort()) {
			const bytes = readFileSync(path);
			hash.update(`${path.slice(dir.length)}\0${bytes.length}\0`).update(bytes);
		}
	}
	return hash.digest("hex");
}

export function recordPass(out: string, scene: string, key: string): void {
	mkdirSync(join(out, scene), { recursive: true });
	writeFileSync(record(out, scene), key);
}

export function passedBefore(out: string, scene: string, key: string): boolean {
	return existsSync(record(out, scene)) && readFileSync(record(out, scene), "utf8") === key;
}
