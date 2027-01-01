/**
 * The display-language compiler: `.i18n/{locale}.json` (inlang message format, generated from the one source tree
 * `i18n/messages/**` by `scripts/i18n/generate.ts`, gitignored) in, typed `m.*()` functions out at
 * `src/lib/paraglide/` (generated, gitignored). ONE options object for the two callers that must agree:
 * `vite.config.ts` (dev and build, recompiles on every catalog edit) and `compileMessages()` (`bun run i18n:compile`,
 * and the `bun test` preload, which has no Vite).
 *
 * Output is physical (`message-modules`), not Vite's default virtual modules: Bun's test loader and `svelte-check`
 * cannot resolve `virtual:` imports, and the test that pins "the compiled `m` has every key of en.json" must run
 * against exactly what the app ships.
 */
import { compile } from "@inlang/paraglide-js";
import fs, {
	mkdirSync,
	readdirSync,
	readFileSync,
	rmSync,
	statSync,
	utimesSync,
	writeFileSync,
} from "node:fs";
import { spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { withCompileLock } from "./compile-lock.ts";
import { PSEUDO_LOCALE, pseudoEnabled } from "./pseudo-env.ts";

export { PSEUDO_LOCALE, pseudoEnabled };

const root = fileURLToPath(new URL("..", import.meta.url));

/** The committed project (en, pt-BR): a release compiles this one, untouched. */
const PROJECT = "./project.inlang";
/** A development build compiles this generated one: the committed settings plus the pseudo-locale. Gitignored (`.i18n/`). */
const DEV_PROJECT = "./.i18n/project.inlang";

/**
 * The inlang settings of a development build: the committed ones with `en-XA` appended to `locales`. The settings
 * file sits in `.i18n/`, so its message path is relative to that folder and its modules are absolute.
 */
export function devProjectSettings(
	committed: { locales: string[]; modules?: string[]; [k: string]: unknown },
	base = root,
) {
	return {
		...committed,
		locales: [...committed.locales, PSEUDO_LOCALE],
		modules: (committed.modules ?? []).map((m) => join(base, m)),
		"plugin.inlang.messageFormat": {
			...(committed["plugin.inlang.messageFormat"] as object),
			pathPattern: "./{locale}.json",
		},
	};
}

/** The ONE options object of Paraglide for a build kind (`pseudo`: see `pseudoEnabled`). */
export function paraglideOptions(pseudo: boolean): Parameters<typeof compile>[0] {
	return {
		project: pseudo ? DEV_PROJECT : PROJECT,
		outdir: "./src/lib/paraglide",
		outputStructure: "message-modules",
		// The locale is a Svelte `$state` (`lib/i18n/locale.svelte.ts`) so a switch re-renders without a reload; never the
		// navigator's language (the Rust side resolves it once: `atlas_core::lang`).
		strategy: ["custom-atlas", "baseLocale"],
		emitTsDeclarations: true,
	};
}

const repo = fileURLToPath(new URL("../../..", import.meta.url));

/**
 * Write `.i18n/{locale}.json` from i18n/messages (only the files that changed, so mtimes stay put when nothing did).
 * Always `bun`, never `process.execPath`: `svelte-kit sync` and `vite` load vite.config.ts (and so this file) in Node,
 * which cannot run the generator's TypeScript.
 */
export function generateMessages(pseudo = pseudoEnabled()): void {
	const run = (script: string, ...args: string[]) => {
		const r = spawnSync("bun", [join(repo, script), "--surface", "desktop", ...args], {
			cwd: repo,
			encoding: "utf8",
		});
		if (r.status !== 0) throw new Error(`${script} failed: ${r.stderr || r.stdout}`);
	};
	run("scripts/i18n/generate.ts");
	const out = join(root, ".i18n");
	if (pseudo) {
		// Generated on every run, from the English just written, so en-XA never goes stale.
		run("scripts/i18n/pseudo.ts");
		const settings = devProjectSettings(
			JSON.parse(readFileSync(join(root, "project.inlang/settings.json"), "utf8")),
		);
		mkdirSync(join(out, "project.inlang"), { recursive: true });
		const file = join(out, "project.inlang/settings.json");
		const next = JSON.stringify(settings, null, "\t") + "\n";
		let current = "";
		try {
			current = readFileSync(file, "utf8");
		} catch {}
		if (next !== current) writeFileSync(file, next);
	} else {
		// A release build has no trace of it: not the catalog, not the project that lists it.
		rmSync(join(out, `${PSEUDO_LOCALE}.json`), { force: true });
		rmSync(join(out, "project.inlang"), { recursive: true, force: true });
	}
	writeOsMessages();
	writeCrewNews(pseudo);
}

/** "What's new in the Crew" as data: the Crew headlines of CHANGELOG.md (and changes/) with their Try lines, in both languages. Generated, gitignored. */
const CREW_NEWS = join(root, "src/lib/crew/news.gen.json");

/**
 * Write `src/lib/crew/news.gen.json` (`scripts/crew-news.ts build`): what the app ships so the page and its dot work with no
 * network. A development build also gets the next release's page (the notes in changes/), so a headline's
 * Try line can be read in the app before the release; a release build only has released versions.
 */
export function writeCrewNews(pseudo: boolean): void {
	const r = spawnSync(
		"bun",
		[join(repo, "scripts/crew-news.ts"), "build", "--out", CREW_NEWS, ...(pseudo ? ["--unreleased"] : [])],
		{ cwd: repo, encoding: "utf8" },
	);
	if (r.status !== 0) throw new Error(`scripts/crew-news.ts build failed: ${r.stderr || r.stdout}`);
}

/** Where `m` gets its messages from: `lib/i18n/m.ts` re-exports it as a namespace. Generated, gitignored. */
const OS_MESSAGES = join(root, "src/lib/i18n/messages.gen.ts");

/**
 * Write `src/lib/i18n/messages.gen.ts`: Paraglide's messages, with `os` added to the inputs of the ones that have it.
 *
 * It is generated, not a Proxy over the namespace, because a bundler cannot see through a Proxy: one wrapper object
 * made every message of the catalog land in the startup chunk (#468). Here each wrapper is its own `/*#__PURE__*\/`
 * export, so a message that no screen reaches is dropped, and the rest ends up in the chunk of the screens that use it.
 * Only the messages with an `os` input need a wrapper; the others stay Paraglide's own functions (`export *`).
 * A message has an `os` input when any language of the catalog declares one.
 */
export function writeOsMessages(): void {
	const dir = join(root, ".i18n");
	const keys = new Set<string>();
	for (const file of readdirSync(dir).filter((f) => f.endsWith(".json")))
		for (const [key, value] of Object.entries(
			JSON.parse(readFileSync(join(dir, file), "utf8")) as Record<string, unknown>,
		))
			if (/"input os"/.test(JSON.stringify(value))) keys.add(key);
	const lines = [
		"// Generated by scripts/paraglide.ts (`bun run i18n:compile`); never edit by hand, never commit.",
		"// Paraglide's messages, with `os` added to the inputs of the ones that have it. See lib/i18n/withOs.ts and m.ts.",
		'import { OS } from "#lib/keys.ts";',
		'import * as g from "#lib/paraglide/messages/_index.js";',
		'import { withOs } from "./withOs.ts";',
		"",
		'export * from "#lib/paraglide/messages/_index.js";',
		"",
		"// A cycle with keys.ts (it builds text through `m`) that is safe: `OS` is only read when a message is called.",
		"const os = () => OS;",
		...[...keys].sort().map((k) => `export const ${k} = /*#__PURE__*/ withOs(g.${k}, os);`),
		"",
	];
	const next = lines.join("\n");
	let current = "";
	try {
		current = readFileSync(OS_MESSAGES, "utf8");
	} catch {}
	if (next !== current) writeFileSync(OS_MESSAGES, next);
}

/**
 * Vite plugin: however many compiled messages change at once, the page reloads once, after the last one. Vite asks for a
 * reload per file, and a compile writes thousands: the page never got to open, and after 30 s the app said that it could
 * not display its window (2027-01-01).
 */
export function oneReloadPerCompile(quietMs = 250) {
	const dir = join(root, "src/lib/paraglide/");
	let timer: ReturnType<typeof setTimeout> | undefined;
	return {
		name: "atlas-i18n-one-reload",
		enforce: "pre" as const,
		hotUpdate: {
			order: "pre" as const,
			handler(
				this: { environment: { name: string; hot: { send(payload: { type: "full-reload" }): void } } },
				{ file }: { file: string },
			) {
				if (!file.startsWith(dir)) return;
				if (this.environment.name === "client") {
					const { hot } = this.environment;
					clearTimeout(timer);
					timer = setTimeout(() => hot.send({ type: "full-reload" }), quietMs);
				}
				return [];
			},
		},
	};
}

/** Vite plugin: regenerate `.i18n` when a message under i18n/messages changes, so Paraglide recompiles. */
export function messagesWatcher(pseudo: boolean) {
	const dir = join(repo, "i18n/messages");
	return {
		name: "atlas-i18n-generate",
		configureServer(server: {
			watcher: { add(p: string): void; on(e: string, f: (p: string) => void): void };
		}) {
			server.watcher.add(dir);
			for (const ev of ["add", "change", "unlink"])
				server.watcher.on(ev, (f) => f.startsWith(dir) && generateMessages(pseudo));
		},
	};
}

/**
 * The mtime of `path`, 0 when it is gone. The freshness check runs outside the compile lock, so another process
 * regenerating `.i18n` or the catalogs can remove an entry between the listing and the stat (#1088).
 */
function mtime(path: string): number {
	try {
		return statSync(path).mtimeMs;
	} catch {
		return 0;
	}
}

/** The newest mtime of the entries directly under `dir` (0 when it does not exist). */
function newest(dir: string): number {
	try {
		return Math.max(0, ...readdirSync(dir).map((f) => mtime(join(dir, f))));
	} catch {
		return 0;
	}
}

/**
 * The newest mtime of anything under `dir`, the folders included (0 when it does not exist): a deleted or renamed file
 * leaves only its folder's time behind.
 */
function newestDeep(dir: string): number {
	let max = mtime(dir);
	let entries;
	try {
		entries = readdirSync(dir, { withFileTypes: true });
	} catch {
		return 0;
	}
	for (const e of entries) {
		const p = join(dir, e.name);
		max = Math.max(max, e.isDirectory() ? newestDeep(p) : mtime(p));
	}
	return max;
}

/**
 * Whether `src/lib/paraglide` is missing, older than its sources (the catalogs under `i18n/messages`, the surface list,
 * the generated inputs and the project settings), or compiled for the other build kind (a release compile must not keep
 * en-XA from a dev run, nor the reverse). `dirs` are the app and repository roots; tests pass their own.
 */
export function isStale(pseudo = pseudoEnabled(), dirs = { app: root, repo }): boolean {
	const outdir = paraglideOptions(pseudo).outdir ?? "";
	let built: number;
	try {
		built = statSync(join(dirs.app, outdir, "messages.js")).mtimeMs;
		const runtime = readFileSync(join(dirs.app, outdir, "runtime.js"), "utf8");
		if (runtime.includes(`"${PSEUDO_LOCALE}"`) !== pseudo) return true;
	} catch {
		return true;
	}
	if (mtime(join(dirs.app, "src/lib/i18n/messages.gen.ts")) === 0) return true;
	// `svelte-kit sync` reads vite.config.ts, which writes the catalogs of a release and takes this one away.
	if (pseudo && mtime(join(dirs.app, ".i18n", `${PSEUDO_LOCALE}.json`)) === 0) return true;
	// The page's data is built from the catalogs and the changelog: no data yet, or a changelog newer than the build, is stale too.
	if (mtime(join(dirs.app, "src/lib/crew/news.gen.json")) === 0 && mtime(join(dirs.repo, "CHANGELOG.md")) > 0)
		return true;
	return (
		Math.max(
			newestDeep(join(dirs.repo, "i18n/messages")),
			mtime(join(dirs.repo, "i18n/surfaces.json")),
			mtime(join(dirs.repo, "CHANGELOG.md")),
			// The notes of changes/ are a development build's next-release page; the directory's own time sees a deleted one.
			mtime(join(dirs.repo, "changes")),
			newest(join(dirs.repo, "changes")),
			newest(join(dirs.app, ".i18n")),
			newest(join(dirs.app, "project.inlang")),
			// What generates and compiles them: these scripts, and the lockfile that pins the compiler.
			mtime(join(dirs.app, "scripts/paraglide.ts")),
			mtime(join(dirs.app, "bun.lock")),
			newest(join(dirs.repo, "scripts/i18n")),
			mtime(join(dirs.repo, "scripts/crew-news.ts")),
			mtime(join(dirs.repo, "scripts/crew-news-data.ts")),
		) > built
	);
}

/**
 * The build kind of the messages already compiled. Tests and `i18n:compile` keep it: a dev server running in the same
 * checkout has the pseudo-locale, they do not need it gone, and taking it out rewrites every message under the open page.
 * `vite build` says its own kind, so a release never has it.
 */
export function compiledKind(app = root): boolean {
	if (pseudoEnabled()) return true;
	try {
		return readFileSync(join(app, "src/lib/paraglide/runtime.js"), "utf8").includes(`"${PSEUDO_LOCALE}"`);
	} catch {
		return false;
	}
}

/**
 * `compile`, writing only what differs and removing only what is gone: whoever reads the folder meanwhile (a dev server,
 * a type check) finds every message, and sees only the changed ones change.
 */
async function compileInPlace(options: Parameters<typeof compile>[0]): Promise<void> {
	const out = resolve(options.outdir ?? "");
	const made = new Set<string>();
	const writeFile = async (path: string, data: string) => {
		made.add(path);
		if ((await fs.promises.readFile(path, "utf8").catch(() => undefined)) !== data)
			await fs.promises.writeFile(path, data);
	};
	await compile({
		...options,
		cleanOutdir: false,
		fs: { ...fs, promises: { ...fs.promises, writeFile } } as unknown as typeof fs,
	});
	for (const e of readdirSync(out, { recursive: true, withFileTypes: true })) {
		const path = join(e.parentPath, e.name);
		if (e.isFile() && !made.has(path)) rmSync(path, { force: true });
	}
	// What `isStale` reads: compiled now, also when no word changed.
	const now = new Date();
	utimesSync(join(out, "messages.js"), now, now);
}

/**
 * Compile the catalogs to `src/lib/paraglide`; with `onlyIfStale`, only when they changed since. Several processes can ask
 * at once (every file of `bun test --parallel` runs the preload): one generates `.i18n` and compiles, the rest wait for
 * it (`compile-lock.ts`). Generating outside the lock let four workers write and remove `.i18n/project.inlang` at once
 * (EPERM in a full gate, #906).
 */
export async function compileMessages(onlyIfStale = false, pseudo = compiledKind()): Promise<void> {
	const build = async () => {
		generateMessages(pseudo);
		const cwd = process.cwd();
		process.chdir(root);
		try {
			await compileInPlace(paraglideOptions(pseudo));
		} finally {
			process.chdir(cwd);
		}
	};
	if (!onlyIfStale) return build();
	await withCompileLock(join(root, ".i18n/compile.lock"), () => isStale(pseudo), build);
}

if (import.meta.main) await compileMessages(true);
