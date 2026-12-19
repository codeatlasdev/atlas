// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * `bun test` preload for component tests: a DOM (happy-dom) and a loader that compiles
 * `.svelte` / `.svelte.ts` with the client compiler, so tests mount real components with
 * real runes. `#lib/*` resolves through package.json `imports` like in the app.
 */
import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterEach, expect, jest } from "bun:test";
import { plugin } from "bun";
import { compile, compileModule } from "svelte/compiler";
import { compileMessages } from "../scripts/paraglide.ts";
import { CREW_TIMER_LEAKERS } from "./crewTimerLeakers.ts";

// Dates in assertions must not depend on the machine running them (`bun run test` also sets TZ and LC_ALL; this keeps a
// bare `bun test <file>` the same).
process.env.TZ = "UTC";

// Without `--conditions browser` Bun resolves Svelte's server build, where `mount` throws: every component test fails
// with an unrelated-looking error. Stop with the reason instead.
if (!Bun.resolveSync("svelte", import.meta.dir).includes("index-client")) {
	throw new Error(
		"Svelte resolved to its server build: run `bun run test` (it passes `--conditions browser`).",
	);
}

GlobalRegistrator.register();
// The suite is written against the macOS app (⌘ shortcuts, glyph labels); happy-dom reports an X11/Win32 platform.
// Platform-specific code takes the platform as a parameter and its Windows/Linux branches are tested explicitly.
Object.defineProperty(navigator, "platform", { value: "MacIntel", configurable: true });

// The kit's layers are `popover` elements (and `<dialog>`s): happy-dom has no Popover API, so this stands in for the
// part the kit calls (`showPopover`, `hidePopover`, `:popover-open`). A real browser provides all of it.
const open = new WeakSet();
HTMLElement.prototype.showPopover ??= function () {
	open.add(this);
};
HTMLElement.prototype.hidePopover ??= function () {
	open.delete(this);
};
const matches = Element.prototype.matches;
Element.prototype.matches = function (selector) {
	return selector === ":popover-open" ? open.has(this) : matches.call(this, selector);
};

// Bun's fake timers take over the native timers, which is what happy-dom's `setTimeout` schedules on, and happy-dom
// batches every zero-delay timeout into one native timer. A zero-delay timeout still pending when `useRealTimers()`
// runs is dropped with that timer, but happy-dom keeps waiting for it: every later `setTimeout(fn, 0)` in the process
// queues behind it and never fires (#1186: the tour, the crew setup and the debug agent tests hung after
// blinkRest.test.ts in one process). Run what is pending first, so the batch is spent when the real timers come back.
const useRealTimers = jest.useRealTimers.bind(jest);
jest.useRealTimers = () => {
	jest.runOnlyPendingTimers();
	return useRealTimers();
};

// A failed read of a crew server schedules its own retry on the one shared store. One that outlives its test fires during
// a later file and rewrites that file's servers, only when the timing allows (SidebarFooterServers saw a second "Retry"
// item in the one-process run). So a test that ends with one pending fails, in the file that left it: call
// `crew.dispose()` in that file's `afterEach`. The store is looked up in the module registry, not imported: a file that
// never loaded it must not load it here.
const checkCrewTimers = () => {
	const loaded = Object.entries(require.cache).find(([path]) =>
		path.endsWith("/src/lib/stores/crew.svelte.ts"),
	);
	const store = loaded?.[1]?.exports?.crew;
	const left = store?.pendingTimers?.() ?? 0;
	if (left === 0) return;
	const file = expect.getState().testPath ?? "";
	if ([...CREW_TIMER_LEAKERS].some((known) => file.endsWith(`/${known}`))) {
		// Known: let it be, but the timer must not reach (and fail) the next file.
		store.cancelRetries();
		return;
	}
	store.dispose();
	throw new Error(
		`this test ended with ${left} retry timer(s) of the crew store pending: they fire inside a later test or file. Call crew.dispose() in the file's afterEach.`,
	);
};
try {
	afterEach(checkCrewTimers);
} catch {
	// Not a test run (test/firstRenderProbe.ts preloads this file in a plain bun process): nothing to check.
}

plugin({
	name: "svelte",
	setup(build) {
		build.onLoad({ filter: /\.svelte$/ }, async ({ path }) => {
			// Svelte 5 strips `lang="ts"` types itself, in the script and in the markup.
			const out = compile(await Bun.file(path).text(), { filename: path, generate: "client", dev: true });
			return { contents: out.js.code, loader: "js" };
		});
		build.onLoad({ filter: /\.svelte\.ts$/ }, async ({ path }) => {
			const js = new Bun.Transpiler({ loader: "ts" }).transformSync(await Bun.file(path).text());
			const out = compileModule(js, { filename: path, generate: "client", dev: true });
			return { contents: out.js.code, loader: "js" };
		});
		// The kit ships its stores (`*.svelte.js`, runes) uncompiled: they must go through the same compiler.
		build.onLoad({ filter: /\.svelte\.js$/ }, async ({ path }) => {
			const out = compileModule(await Bun.file(path).text(), {
				filename: path,
				generate: "client",
				dev: true,
			});
			return { contents: out.js.code, loader: "js" };
		});
	},
});

// The display language: compile the catalogs when they changed (the same compiler and options as Vite), then register
// the Svelte-state locale strategy so every `m.*()` in a test reads it. Tests run in the base language ("en");
// a test that needs another one sets it with `inLocale` (test/locale.ts) and gets "en" back.
await compileMessages(true);
await import("#lib/i18n/locale.svelte.ts");

// The Tauri JS API is mocked once for the whole run (see test/tauri.ts); files install their fakes with `tauriMock`.
await import("./tauri.ts");
