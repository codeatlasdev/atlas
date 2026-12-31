/** The gallery's page, built for one run and served from this machine. */
import { mkdirSync, readdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { build, preview } from "vite";
import { SITE, SITES } from "./vite.config.ts";

/** Pages built by runs that are over: one that was killed leaves its own behind. */
function sweep() {
	mkdirSync(SITES, { recursive: true });
	for (const pid of readdirSync(SITES)) {
		try {
			process.kill(Number(pid), 0);
		} catch {
			rmSync(join(SITES, pid), { recursive: true, force: true });
		}
	}
}

export async function serve(): Promise<{ base: string; close(): Promise<void> }> {
	const configFile = join(import.meta.dirname, "vite.config.ts");
	// Svelte's runtime picks its checks (and the source line of every element) from the build's environment.
	process.env.NODE_ENV = "development";
	sweep();
	await build({ configFile, mode: "development" });
	const server = await preview({ configFile, mode: "development", preview: { port: 0 } });
	return {
		base: `${server.resolvedUrls!.local[0]}gallery/`,
		close: async () => {
			await server.close();
			rmSync(SITE, { recursive: true, force: true });
		},
	};
}
