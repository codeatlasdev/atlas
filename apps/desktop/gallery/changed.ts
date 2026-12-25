/** `--changed`: the scenes whose imports reach a file that differs from where the branch left `origin/main`. */
import { existsSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";

const IMPORTS = /(?:\bfrom\s*|\bimport\s*\(?\s*)["']((?:#lib|\.{1,2}\/)[^"']*)["']/g;

/** Every file of this app that `entry` imports, itself included. */
export function reach(app: string, entry: string): Set<string> {
	const seen = new Set<string>();
	const todo = [entry];
	while (todo.length) {
		const file = todo.pop()!;
		if (seen.has(file)) continue;
		seen.add(file);
		if (!/\.(ts|svelte)$/.test(file)) continue;
		for (const [, spec] of readFileSync(file, "utf8").matchAll(IMPORTS)) {
			const base = spec.startsWith("#lib")
				? join(app, "src/lib", spec.slice(4))
				: resolve(dirname(file), spec);
			const hit = [base, `${base}.ts`, join(base, "index.ts")].find(
				(p) => existsSync(p) && statSync(p).isFile(),
			);
			if (hit) todo.push(hit);
		}
	}
	return seen;
}

/** A change that no import names (styles, words, the runner itself) touches every scene. */
const EVERY =
	/^(i18n\/messages\/|apps\/desktop\/(gallery\/(?!scenes\/)|src\/app\.(css|html)|package\.json|bun\.lock))/;

export function changedScenes(app: string, repo: string, scenes: string[], files: string[]): string[] {
	if (files.some((f) => EVERY.test(f))) return scenes;
	const changed = new Set(files);
	return scenes.filter((name) =>
		[...reach(app, join(app, "gallery/scenes", `${name}.ts`))].some((f) => changed.has(relative(repo, f))),
	);
}
