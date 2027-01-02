/** One page is one scene in one state: `?scene=changes&state=duplicate`. */
import { flushSync, mount } from "svelte";
import { setLocale as setKitLocale } from "@codeatlasdev/ui";
import { installBackend, type Fake } from "./backend.ts";
import { keptStart } from "./kept.ts";
import { ownStorage } from "./ownStorage.ts";
import { movedByNotice } from "./notice.ts";
import * as probe from "./probe.ts";
import type { Scene } from "./scene.ts";
import { lines, STATES, transform, type State } from "./states.ts";

// The runner hears the console only: an uncaught error is said there too, and every error with its stack.
const said = console.error.bind(console);
console.error = (...args: unknown[]) => {
	if (window.__left) return;
	said(args.map((v) => (v instanceof Error ? `${v.message}\n${v.stack}` : String(v))).join(" "));
};
addEventListener("error", (e) => console.error(e.error ?? e.message));
addEventListener("unhandledrejection", (e) => {
	console.error("Unhandled Promise Rejection:", e.reason);
	// WebKit does not say which file of a failed import never came: it lists it as a request with no body.
	if (/^Importing a module/.test(e.reason?.message))
		console.error(
			"requests with no body:",
			performance
				.getEntriesByType("resource")
				.filter((r) => !(r as PerformanceResourceTiming).decodedBodySize)
				.map((r) => `${r.name} after ${Math.round(r.duration)} ms`)
				.join(", ") || "none",
		);
});

const scenes = import.meta.glob<{ default: Scene }>("./scenes/*.ts");

const query = new URLSearchParams(location.search);
const state = (query.get("state") ?? "happy") as State;
const name = query.get("scene") ?? "";
/** A whole window of the website's pictures (`window/scenes.ts`): made for them, so no runner judges it. */
const whole = query.get("window");
if (whole) window.__windows = () => import("./window/scenes.ts");
const load = whole
	? async () => ({ default: (await window.__windows()).WINDOWS[whole]!() })
	: scenes[`./scenes/${name}.ts`];

if (query.has("fixtures")) {
	// The rules' own test: the runner puts each fixture in the page and asks.
	window.__fixtures = async (html, then) => {
		document.body.innerHTML = html;
		// A popover in the page before the dialog, as a card that was already on screen.
		const older = [...document.querySelectorAll<HTMLElement>("[popover]")];
		for (const piece of older) piece.showPopover();
		if (then) document.body.insertAdjacentHTML("beforeend", then);
		document.querySelector("dialog")?.showModal();
		// Shown again, it is over the dialog.
		for (const piece of older.filter((p) => p.hasAttribute("data-raise"))) {
			piece.hidePopover();
			piece.showPopover();
		}
		for (const t of document.querySelectorAll<HTMLTemplateElement>("template[data-into]"))
			document.querySelector(t.dataset.into!)!.append(t.content);
		return probe.layout();
	};
} else if (!load) {
	document.body.innerHTML = Object.keys(scenes)
		.map((f) => f.slice("./scenes/".length, -".ts".length))
		.flatMap((s) =>
			STATES.map((t) => `<a style="display:block" href="?scene=${s}&state=${t}">${s} · ${t}</a>`),
		)
		.join("");
} else {
	// Pages judged at the same time share the browser's storage: one that starts empty would take away what another wrote.
	Object.defineProperty(window, "localStorage", { value: ownStorage() });
	// What draws on a loop in script (a crewmate's face) rests under reduced motion: a page left moving keeps a core busy.
	const media = window.matchMedia.bind(window);
	window.matchMedia = (q) =>
		q.includes("prefers-reduced-motion")
			? Object.defineProperty(media(q), "matches", { value: !q.includes("no-preference") })
			: media(q);
	// The fake answers the module graph's first calls too, so it is there before any app module loads.
	const handlers: Record<string, unknown> = {};
	const locale = state === "pseudo" ? "en-XA" : state === "pt-BR" || state === "narrow" ? "pt-BR" : "en";
	const fake = installBackend(handlers, state, locale);
	const { default: scene } = await load();
	Object.assign(handlers, scene.backend);

	const given =
		typeof scene.props === "function"
			? scene.props({
					text: (file) => lines(state, file),
					data: <T>(value: T) => transform(state, value) as T,
				})
			: (scene.props ?? {});

	const [{ bootLocale, followLocale }, { isBenign }, { default: Host }, { default: view }] =
		await Promise.all([
			import("#lib/i18n/locale.svelte.ts"),
			import("#lib/errors/report.ts"),
			import("./Host.svelte"),
			scene.component(),
		]);
	const { openExternalLinks } = await import("#lib/nativeUi.ts");
	openExternalLinks(document);
	followLocale(setKitLocale);
	await bootLocale();
	// What the app had loaded before this screen could be opened answers, whatever the screen's own calls then do.
	const own = state === "never" || state === "late" || state === "reject";
	if (own) fake.state = "happy";
	await scene.setup?.();
	fake.state = state;
	fake.calls.length = 0;

	const crashes: string[] = [];
	probe.recordFrames(document.body);
	// The system's file picker leaves nothing in the page: opening it is a call, like the host's, and none opens here.
	document.addEventListener(
		"click",
		(e) => {
			if (!(e.target instanceof HTMLInputElement) || e.target.type !== "file") return;
			e.preventDefault();
			fake.calls.push({ cmd: "picker:files", args: {} });
		},
		true,
	);
	// Never the clipboard of the machine that runs this: WebKit refuses it to a window nobody sees, and it is its owner's.
	const copied = async () => void fake.calls.push({ cmd: "clipboard:write", args: {} });
	Object.defineProperty(navigator, "clipboard", {
		value: { writeText: copied, write: copied, readText: async () => "", read: async () => [] },
	});
	// CI's Macs have it on and a desk's usually does not: one state has it everywhere, so both see the same.
	if (state === "narrow") probe.reduceMotion();
	const host = mount(Host, {
		target: document.body,
		props: {
			view,
			frame: scene.frame,
			inside: scene.inside,
			// A callback is the other way out of a component: a press that only calls one did something.
			props: Object.fromEntries(
				Object.entries(given).map(([k, v]) => [
					k,
					k.startsWith("on") && typeof v === "function"
						? (...args: unknown[]) => (fake.calls.push({ cmd: `prop:${k}`, args: {} }), v(...args))
						: v,
				]),
			),
			// WebKit's stack does not carry the message; the development build marks a component with its file.
			oncrash: (e: unknown) => {
				// A frame around a page (`PageGate`) is not to blame for what the page throws.
				const blamed = (given.page ?? view) as object;
				const mark = Object.getOwnPropertySymbols(blamed).find((s) => s.description === "filename");
				const file = mark ? String((blamed as Record<symbol, unknown>)[mark]) : "";
				crashes.push(`${e instanceof Error ? e.message.split("\n")[0] : String(e)}\n${file}:1`);
			},
		},
	});
	scene.open?.();

	window.__gallery = {
		...probe,
		movedByNotice,
		keptStart,
		fake,
		crashes,
		/** Words the scene itself put there: they are not the app's to translate. */
		given: () => fake.answers + JSON.stringify([scene.backend, given]),
		/** The project list is read again, as when an agent or the CLI adds a worktree. */
		async refresh() {
			if (!("projects_list" in scene.backend)) return false;
			const { store } = await import("#lib/stores/projects.svelte.ts");
			await store.refresh();
			return true;
		},
		benign: isBenign,
		overlay: !!scene.open,
		settle: (quiet?: number) => probe.settle(() => fake.pending, quiet),
		/** Leaving a screen that is not an overlay and coming back to it. */
		remount() {
			flushSync(() => host.show(false));
			flushSync(() => host.show(true));
		},
		open: () => scene.open?.(),
	};
}

declare global {
	interface Window {
		/** The runner is going to another page: the downloads this one had open fail, which says nothing about it. */
		__left?: boolean;
		/** The website's windows and takes, and the beats of the take under way (`window/shoot.ts`). */
		__windows(): Promise<typeof import("./window/scenes.ts")>;
		__beats: ReturnType<(typeof import("./window/scenes.ts"))["TAKES"][string]["beats"]>;
		__fixtures(html: string, then?: string): Promise<ReturnType<typeof probe.layout>>;
		__gallery: Omit<typeof probe, "settle"> & {
			fake: Fake;
			crashes: string[];
			benign(text: string): boolean;
			given(): string;
			refresh(): Promise<boolean>;
			movedByNotice: typeof movedByNotice;
			keptStart: typeof keptStart;
			overlay: boolean;
			settle(quiet?: number): Promise<void>;
			remount(): void;
			open(): void;
		};
	}
}
