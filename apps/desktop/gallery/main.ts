/** One page is one scene in one state: `?scene=changes&state=duplicate`. */
import { flushSync, mount } from "svelte";
import { setLocale as setKitLocale } from "@codeatlasdev/ui";
import { installBackend, type Fake } from "./backend.ts";
import { movedByNotice } from "./notice.ts";
import * as probe from "./probe.ts";
import type { Scene } from "./scene.ts";
import { lines, STATES, transform, type State } from "./states.ts";

// The runner hears the console only: an uncaught error is said there too, and every error with its stack.
const said = console.error.bind(console);
console.error = (...args: unknown[]) =>
	said(args.map((v) => (v instanceof Error ? `${v.message}\n${v.stack}` : String(v))).join(" "));
addEventListener("error", (e) => console.error(e.error ?? e.message));
addEventListener("unhandledrejection", (e) => console.error("Unhandled Promise Rejection:", e.reason));

const scenes = import.meta.glob<{ default: Scene }>("./scenes/*.ts");

const query = new URLSearchParams(location.search);
const state = (query.get("state") ?? "happy") as State;
const name = query.get("scene") ?? "";
const load = scenes[`./scenes/${name}.ts`];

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
	localStorage.clear();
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
	const variant = String(import.meta.env.VITE_VARIANT ?? "base");
	(window as any).__notail = variant.includes("notail");
	(window as any).__rect = variant.includes("rect");
	(window as any).__style = variant.includes("text") ? "text" : "attr";
	if (variant.includes("notrans"))
		document.head.append(
			Object.assign(document.createElement("style"), {
				textContent: "*, *::before, *::after { transition: none !important; animation: none !important }",
			}),
		);
	if (variant.includes("late")) await new Promise((r) => setTimeout(r, 1500));
	if (variant.includes("block"))
		document.head.append(
			Object.assign(document.createElement("style"), {
				textContent:
					"[data-corner-scroll] { display: block !important } [data-corner-scroll] > .space { margin-top: 0 !important }",
			}),
		);
	// PROBE: every move of a conversation's position, who made it, and what the box was then.
	const W: unknown[] = ((window as any).__W = []);
	const native = Object.getOwnPropertyDescriptor(Element.prototype, "scrollTop")!;
	const is = (e: any) => e?.matches?.("[data-corner-scroll]");
	const which = (e: Element) => [...document.querySelectorAll("[data-corner-scroll]")].indexOf(e);
	const box = (e: any) => [
		native.get!.call(e),
		e.clientHeight,
		e.scrollHeight,
		e.querySelectorAll(".row").length,
		e.querySelector(".space")?.className.includes("tail"),
		e.querySelector(".win")?.getAttribute("style"),
		e.closest("[data-corner-room]")?.style.getPropertyValue("--corner-room"),
	];
	const say = (k: string, e: any, x: unknown = "") =>
		W.length < 260 && which(e) < 1 && W.push([Math.round(performance.now()), k, x, ...box(e)]);
	const shape = (e: any) => {
		const s = e.querySelector(".space"),
			w = e.querySelector(".win"),
			r = (x: any) => {
				const b = x.getBoundingClientRect();
				return [
					Math.round(b.top - e.getBoundingClientRect().top + native.get!.call(e)),
					Math.round(b.height),
				];
			};
		const c = getComputedStyle(s);
		return {
			space: r(s),
			win: r(w),
			pad: c.paddingTop,
			h: c.height,
			mt: c.marginTop,
			attr: s.getAttribute("style"),
			anim: s
				.getAnimations({ subtree: true })
				.map((a: any) => `${a.constructor.name}:${a.transitionProperty ?? a.animationName}:${a.playState}`)
				.slice(0, 4),
			tr: `${c.transitionProperty}/${c.transitionDuration}`,
			ready: document.readyState,
			links: [...document.querySelectorAll("link[rel=stylesheet]")]
				.map((l: any) => (l.sheet ? 1 : 0))
				.join(""),
			sum: [...e.querySelectorAll(".row")].reduce((n: number, x: any) => n + x.offsetHeight, 0),
		};
	};
	Object.defineProperty(Element.prototype, "scrollTop", {
		configurable: true,
		get: native.get,
		set(v) {
			const before = is(this) ? native.get!.call(this) : 0;
			native.set!.call(this, v);
			if (is(this))
				say("set", this, [
					before,
					v,
					JSON.stringify(shape(this)),
					(new Error().stack ?? "")
						.split("\n")
						.slice(1, 6)
						.map((l) => l.split("@")[0]!.slice(0, 24))
						.join("<"),
				]);
		},
	});
	for (const name of ["scrollIntoView", "focus", "scrollTo", "scrollBy"] as const) {
		const real = (HTMLElement.prototype as any)[name];
		(HTMLElement.prototype as any)[name] = function (...a: unknown[]) {
			const s = document.querySelector("[data-corner-scroll]");
			if (s) say(name + " before", s, `${this.tagName}.${this.className}`.slice(0, 60));
			const r = real.apply(this, a);
			if (s) say(name + " after", s);
			return r;
		};
	}
	document.addEventListener("scroll", (e) => is(e.target) && say("event", e.target, shape(e.target)), true);
	document.addEventListener(
		"wheel",
		(e) => say("wheel", document.querySelector("[data-corner-scroll]")),
		true,
	);
	(window as any).__say = (k: string) => {
		const s = document.querySelector("[data-corner-scroll]");
		if (s) say(k, s);
	};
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
		__fixtures(html: string, then?: string): Promise<ReturnType<typeof probe.layout>>;
		__gallery: Omit<typeof probe, "settle"> & {
			fake: Fake;
			crashes: string[];
			benign(text: string): boolean;
			given(): string;
			refresh(): Promise<boolean>;
			movedByNotice: typeof movedByNotice;
			overlay: boolean;
			settle(quiet?: number): Promise<void>;
			remount(): void;
			open(): void;
		};
	}
}
