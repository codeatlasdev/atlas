/**
 * The gallery's own page, outside `src/routes`, so nothing here reaches the app bundle. `run.ts` builds it once, with
 * Svelte's development checks and its file-and-line metadata, and serves the files: a dev server would send hundreds of
 * modules to every page. `bunx vite --config gallery/vite.config.ts` shows the scenes in a browser while writing one.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { paraglideVitePlugin } from "@inlang/paraglide-js";
import { caThemePlugin } from "@codeatlasdev/ui/vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig, type Plugin } from "vite";
import { generateMessages, paraglideOptions } from "../scripts/paraglide.ts";

const app = fileURLToPath(new URL("..", import.meta.url));

/** The app's own pre-paint theme script, so the gallery starts as the window does. */
const themeInit: Plugin = {
	name: "gallery-theme-init",
	transformIndexHtml: () => {
		const script = readFileSync(`${app}src/app.html`, "utf8").match(
			/<script id="ca-theme-init">([\s\S]*?)<\/script>/,
		);
		if (!script) throw new Error("src/app.html has no ca-theme-init script");
		// Dark, whatever the machine prefers, so a picture means the same everywhere.
		// `?scheme=light` is for looking at a screen in the light theme while writing it.
		const dark = `localStorage.setItem("ca-scheme", /[?&]scheme=light/.test(location.search) ? '"light"' : '"dark"');`;
		return [{ tag: "script", children: dark + script[1], injectTo: "head-prepend" }];
	},
};

/** Each run builds its own page: two at once in one checkout would empty the folder the other serves. */
export const SITES = `${app}node_modules/.vite-gallery-sites`;
export const SITE = `${SITES}/${process.pid}`;

/** A page is loaded again after every press; Vite's preview has each of its files asked for again every time. */
const keepAssets: Plugin = {
	name: "gallery-keep-assets",
	configurePreviewServer: (server) => {
		server.middlewares.use("/assets", (_request, response, next) => {
			// Their names carry the hash of what is in them.
			response.setHeader("Cache-Control", "max-age=31536000, immutable");
			next();
		});
	},
};

export default defineConfig(() => {
	// With the pseudo-locale: the longest words the app can show are on trial.
	generateMessages(true);
	const paraglide = paraglideOptions(true);
	return {
		// The app is the root, so its packages are found and compiled as for the app; the page is `/gallery/`.
		root: app,
		publicDir: `${app}static`,
		cacheDir: `${app}node_modules/.vite-gallery`,
		plugins: [
			paraglideVitePlugin({
				...paraglide,
				project: join(app, paraglide.project),
				outdir: join(app, paraglide.outdir),
			}),
			caThemePlugin(),
			themeInit,
			keepAssets,
			svelte({ compilerOptions: { dev: true } }),
		],
		// The app's own `imports` entry, said to Vite too: a `#lib` module is source to compile, never a dependency.
		resolve: { alias: { "#lib": `${app}src/lib` } },
		build: {
			outDir: SITE,
			emptyOutDir: true,
			minify: false,
			reportCompressedSize: false,
			chunkSizeWarningLimit: 100_000,
			rolldownOptions: { input: `${app}gallery/index.html` },
		},
		server: { fs: { allow: [fileURLToPath(new URL("../../..", import.meta.url))] } },
		logLevel: "error" as const,
	};
});
