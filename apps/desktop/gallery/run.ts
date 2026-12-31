/**
 * `bun run ui:check [scene...|--changed] [--shard i/n] [--resume] [--json] [--dry-run]`: every scene in every state, in headless
 * WebKit, against the same rules. Says each scene as it ends; writes `ui-out/report.json` and a picture per finding
 * (`GALLERY_PICTURES=1`: per state too). `--resume` leaves out the scenes that passed on the same built page (`resume.ts`).
 * Exit 0 clean, 1 findings, 2 could not run.
 *
 * What the layout rules do NOT see, kept short so that a scene stays cheap:
 * - layers are not opened in `happy` (English): only in `pt-BR`, `long`, `pseudo` (wide) and `narrow` (pt-BR);
 * - a button that does not say it opens something is pressed for a layer only in `narrow`;
 * - a tooltip is tried only where the kit marks its trigger (`data-state`), and one control speaks for all that the
 *   same line draws in the same third of the window;
 * - motion: scenes rest (reduced motion, no CSS animation) once their first frames are judged;
 * - the order of layers (a card or notice already there, then a dialog) is judged on fixtures and on whatever a scene
 *   already has open; no scene opens one piece and then a dialog.
 */
import { mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { resolveBase } from "../../../scripts/lib/base.ts";
import { launch, type Browser, type Tab } from "./browser.ts";
import { changedScenes } from "./changed.ts";
import { FIXTURES } from "./fixtures.ts";
import type { LayoutFinding } from "./layout.ts";
import type {} from "./main.ts";
import type { Target } from "./probe.ts";
import { notPassed, pageKey, recordPass } from "./resume.ts";
import { isKept } from "./typed.ts";
import {
	destructive,
	judgeFrames,
	NARROW,
	STATES,
	WIDE,
	type State,
} from "./states.ts";
import { serve } from "./site.ts";
import { SITE } from "./vite.config.ts";
import { applyWaivers, verdict } from "./waivers.ts";

export interface Finding {
	scene: string;
	state: State;
	rule:
		| "crash"
		| "console"
		| "way-out"
		| "text-lost"
		| "needs-blur"
		| "unnamed"
		| "ticks-lost"
		| "untranslated"
		| "destructive"
		| "dead-control"
		| "empty"
		| "empty-strip"
		| "moved"
		| "moved-by-notice"
		| "answer-start"
		| "frozen"
		| LayoutFinding["rule"];
	selector: string;
	/** `apps/desktop/…:line`, or empty when no element is to blame. */
	source: string;
	detail: string;
	picture: string;
}

const app = join(import.meta.dirname, "..");
const repo = join(app, "../..");
const out = join(app, "ui-out");
/** Pages at once, over all scenes. Each can hold a core: three leave a desk machine usable, CI's Mac has three in all. */
const PARALLEL =
	Number(process.env.GALLERY_PARALLEL) ||
	Math.max(1, Math.min(3, availableParallelism() - 1));
/** Pages of its own a state gets before a browser that does not answer is a failure. */
const ATTEMPTS = 3;
const MARKER = "gallery-marker-";
/** A press answered later than this is a page that stopped answering. A healthy one answers within a second. */
const PRESS_MS = 20_000;

class Frozen extends Error {
	constructor(readonly target: Target) {
		super(`the browser did not answer after pressing ${target.selector}`);
	}
}
const LAYOUT_RULES = new Set<string>([
	"spill",
	"offscreen",
	"overlap",
	"cut",
	"off-line",
	"under-scrim",
	"over-modal",
	"under-notice",
	"under-window-buttons",
	"uneven-pair",
]);

async function open(page: Tab, url: string) {
	await page.goto(url);
	await page.waitForGlobal("__gallery", 60_000);
	await page.evaluate(() => window.__gallery.settle());
}

class Run {
	findings: Finding[] = [];
	unmocked = new Set<string>();
	errors: string[] = [];
	private logging: Promise<void>[] = [];
	private reported = new Set<string>();

	constructor(
		private page: Tab,
		private base: string,
		private scene: string,
		private state: State,
		/** Controls another state already pressed with nothing to say. */
		private pressed: Set<string>,
		/** What the `happy` page of this scene read, in English. */
		private english: Set<string>,
	) {
		page.onError((text) =>
			this.logging.push(text.then((t) => void this.errors.push(t))),
		);
	}

	private url = () => `${this.base}?scene=${this.scene}&state=${this.state}`;

	async add(
		rule: Finding["rule"],
		selector: string,
		source: string,
		detail: string,
	) {
		const key = `${rule}|${selector}|${source}|${rule === "text-lost" ? detail : ""}`;
		if (this.reported.has(key)) return;
		this.reported.add(key);
		const picture = `${this.scene}/${this.state}.${this.findings.length + 1}-${rule}.png`;
		// A WebKit page on a loaded machine may not give a picture: the finding stands without one.
		const pictured = await this.page.screenshot(join(out, picture)).then(
			() => picture,
			() => "",
		);
		const file =
			source && !source.startsWith("apps/")
				? `apps/desktop/${source.replace(/^\.\.\//, "")}`
				: source;
		this.findings.push({
			scene: this.scene,
			state: this.state,
			rule,
			selector,
			source: file,
			detail,
			picture: pictured,
		});
	}

	/** A press (click, focus, right click) and then an answer from the page, within `PRESS_MS`. */
	private async answered<R>(
		target: Target,
		press: () => Promise<R>,
	): Promise<R> {
		const late = Promise.withResolvers<never>();
		const timer = setTimeout(() => late.reject(new Frozen(target)), PRESS_MS);
		const answer = async () => {
			const result = await press();
			await this.page.evaluate(() => 1);
			return result;
		};
		try {
			return await Promise.race([answer(), late.promise]);
		} finally {
			clearTimeout(timer);
		}
	}

	/** Said twice, by two pages: the app's, not the browser's. No picture: a frozen page gives none. */
	frozen({ selector, source }: Target) {
		this.findings.push({
			scene: this.scene,
			state: this.state,
			rule: "frozen",
			selector,
			source: source && `apps/desktop/${source.replace(/^\.\.\//, "")}`,
			detail: `the page stopped answering after pressing ${selector}`,
			picture: "",
		});
	}

	/** Rule 1: no error card, no console error. */
	async healthy(after: string) {
		const crashes = await this.page.evaluate(() =>
			window.__gallery.crashes.splice(0),
		);
		// Said after every step: a press may be the first to call a command.
		for (const c of await this.page.evaluate(
			() => window.__gallery.fake.unmocked,
		))
			this.unmocked.add(c);
		await Promise.all(this.logging.splice(0));
		// The app's own list of notices that are not errors; WebKit echoes an uncaught one with no text at all.
		const errors = await this.page.evaluate(
			(all) => all.filter((t) => t.trim() && !window.__gallery.benign(t)),
			this.errors.splice(0),
		);
		for (const [rule, list] of [
			["crash", crashes],
			["console", errors],
		] as const)
			for (const text of list) {
				const at = text.match(
					/(src\/[\w./()-]+\.(?:svelte|ts))(?:\?[^:]*)?:(\d+)/,
				);
				const message =
					rule === "crash" ? text.split("\n")[0] : text.trim().slice(0, 300);
				await this.add(rule, after, at ? `${at[1]}:${at[2]}` : "", message);
			}
		return !crashes.length;
	}

	private async fresh() {
		await open(this.page, this.url());
		// CSS motion too, once nothing judges the frames.
		await this.page.evaluate(() => window.__gallery.still());
	}

	private press = async (i: number, list: "controls" | "fields") =>
		(await this.page.element(([i, list]) => window.__gallery[list]()[i], [
			i,
			list,
		] as const))!;

	async run() {
		// Not `fresh`: the frames of this first load are judged with their motion.
		await open(this.page, this.url());
		if (process.env.GALLERY_PICTURES)
			await this.page.screenshot(join(out, this.scene, `${this.state}.png`));
		// One shift moves everything under it: the first of each kind speaks for all.
		const jumps = judgeFrames(
			await this.page.evaluate(() => window.__gallery.frames),
		);
		await this.page.evaluate(() => {
			window.__gallery.stopFrames();
			window.__gallery.still();
		});
		for (const rule of ["empty", "moved"] as const) {
			const all = jumps.filter((f) => f.rule === rule);
			if (!all.length) continue;
			const [f] = all;
			const source = f.anchor?.match(/ (\S+:\d+)$/)?.[1] ?? "";
			const selector =
				f.anchor?.slice(0, f.anchor.length - source.length).trim() ?? "scene";
			const more = all.length > 1 ? ` (and ${all.length - 1} more)` : "";
			await this.add(rule, selector, source, f.detail + more);
		}
		if (!(await this.healthy("on load"))) return;
		for (const f of await this.page.evaluate(() =>
			window.__gallery.cardStrips(),
		))
			await this.add("empty-strip", f.selector, f.source, f.detail);
		await this.translated();
		await this.wayOut();
		if (this.state === "never") return;
		if (this.state === "happy") await this.typed();
		if (["happy", "pt-BR", "narrow"].includes(this.state)) {
			await this.fresh();
			for (const f of await this.page.evaluate(() =>
				window.__gallery.movedByNotice(),
			))
				await this.add("moved-by-notice", f.selector, "", f.detail);
			// The narrow state has Reduce motion on.
			await this.fresh();
			for (const f of await this.page.evaluate(() =>
				window.__gallery.keptStart(),
			))
				await this.add("answer-start", f.selector, "", f.detail);
		}
		// What a control does depends on there being data, none, or a refusal, and on whether it fits. Words and
		// timing change none of that.
		if (["happy", "empty", "reject", "narrow"].includes(this.state))
			await this.controls();
		if (["happy", "long", "pt-BR", "pseudo", "narrow"].includes(this.state))
			await this.layout();
	}

	private async judgeLayout() {
		for (const f of await this.page.evaluate(() => window.__gallery.layout()))
			await this.add(f.rule, f.selector, f.source, f.detail);
	}

	/** The layout rules on the page as it opens, then with every layer a focus, a right click or a press can open. */
	private async layout() {
		const settle = () => this.page.evaluate(() => window.__gallery.settle());
		const count = () => this.page.evaluate(() => window.__gallery.layers());
		await this.fresh();
		await this.judgeLayout();
		// Layers are opened in the languages a person reads long words in: pt-BR (wide and narrow), the 45 letter word
		// and the pseudo-locale. English is judged as drawn.
		if (this.state === "happy") return;
		const total = await this.page.evaluate(
			() => window.__gallery.controls().length,
		);
		// A plain button may open a dialog: pressed once, in the narrow window.
		const press = this.state === "narrow";
		let dirty = false;
		/** Controls one line of code draws (the rows of a list) open the same layer: the first speaks for them. */
		const tried = new Set<string>();
		const kinds = await this.page.evaluate(() =>
			window.__gallery.controls().map((e) => {
				const d = window.__gallery.describe(e);
				// One per third of the window: a menu that fits from the top row may not fit from a middle one.
				const band = Math.floor(
					(3 * e.getBoundingClientRect().y) / innerHeight,
				);
				return `${e.tagName} ${e.className} ${d.source} ${band}`;
			}),
		);
		for (let i = 0; i < total; i++)
			for (const how of ["focus", "context", "press"] as const) {
				if (dirty) await this.fresh();
				dirty = false;
				if (tried.has(`${how} ${kinds[i]}`)) continue;
				tried.add(`${how} ${kinds[i]}`);
				const element = await this.press(i, "controls");
				if (!element) continue;
				const target = await element.evaluate((e) =>
					window.__gallery.describe(e as Element),
				);
				const [opens, disabled, tip] = await element.evaluate((e) => [
					e.hasAttribute("aria-haspopup") || e.hasAttribute("aria-expanded"),
					e.matches(":disabled, [aria-disabled='true']"),
					// The kit marks what a tooltip hangs from.
					e.hasAttribute("data-state"),
				]);
				if (how === "focus" && !tip) continue;
				if (how === "press" && (disabled || !(press || opens))) continue;
				const before = await count();
				const page = await this.page.evaluate(() =>
					window.__gallery.signature(),
				);
				// No focus before a right click: the pointer leaves the row for the menu, and what shows only on hover is
				// gone again, which is when a menu hanging from it lands outside the window.
				if (how === "focus")
					await this.answered(target, () =>
						element.evaluate((e) => (e as HTMLElement).focus()),
					);
				else if (how === "context") {
					const taken = await this.answered(target, () =>
						element.evaluate((e) => {
							// A pointer is always inside the window.
							e.scrollIntoView({ block: "nearest", inline: "nearest" });
							const r = e.getBoundingClientRect();
							return !e.dispatchEvent(
								new MouseEvent("contextmenu", {
									bubbles: true,
									cancelable: true,
									clientX: r.x + r.width / 2,
									clientY: r.y + r.height / 2,
								}),
							);
						}),
					);
					// Nobody took the right click: there is no menu to wait for.
					if (!taken) continue;
				}
				// What cannot be pressed is `dead-control`'s to say.
				else if (how === "press")
					await this.answered(target, () => element.click(2000)).catch((e) => {
						if (e instanceof Frozen) throw e;
					});
				await settle();
				if ((await count()) > before) {
					await this.judgeLayout();
					await this.page.press("Escape");
				}
				await element.evaluate((e) => (e as HTMLElement).blur());
				await settle();
				dirty =
					(await count()) !== before ||
					(await this.page.evaluate(() => window.__gallery.signature())) !==
						page;
			}
	}

	/** A sentence the English page shows too, that no data put there, was never translated. */
	private async translated() {
		if (this.state !== "happy" && this.state !== "pt-BR") return;
		const { phrases, given } = await this.page.evaluate(() => ({
			phrases: window.__gallery.phrases(),
			given: window.__gallery.given(),
		}));
		for (const text of phrases)
			if (this.state === "happy") this.english.add(text);
			else if (
				this.english.has(text) &&
				text.match(/\p{L}{2,}/gu)!.some((word) => !given.includes(word))
			)
				await this.add(
					"untranslated",
					text,
					"",
					"the pt-BR page shows the English words",
				);
	}

	/** Rule 2: an overlay closes, or asks; a refused screen still has something to press. */
	private async wayOut() {
		const { dialogs, overlay, usable } = await this.page.evaluate(() => ({
			dialogs: window.__gallery.dialogs(),
			overlay: window.__gallery.overlay,
			usable: window.__gallery
				.controls()
				.some((e) => !window.__gallery.describe(e).disabled),
		}));
		if (!overlay) {
			if (this.state === "reject" && !usable)
				await this.add(
					"way-out",
					"scene",
					"",
					"nothing to retry or leave with after a refused answer",
				);
			return;
		}
		if (!dialogs) return;
		await this.page.press("Escape");
		await this.page.evaluate(() => window.__gallery.settle());
		if (
			(await this.page.evaluate(() => window.__gallery.dialogs())) === dialogs
		)
			await this.add(
				"way-out",
				"dialog",
				"",
				"Escape neither closes it nor asks",
			);
		await this.healthy("after Escape");
		await this.fresh();
	}

	/** Rule 3: typed words survive leaving, coming back and a refused submit. */
	private async typed() {
		for (const after of [
			"leaving and coming back",
			"a project refresh",
			"a refused submit",
		]) {
			await this.fresh();
			const count = await this.page.evaluate(
				() => window.__gallery.fields().length,
			);
			if (!count) return;
			const typed: { text: string; target: Target }[] = [];
			for (let i = 0; i < count; i++) {
				const field = await this.press(i, "fields");
				const target = await field.evaluate((e) =>
					window.__gallery.describe(e as Element),
				);
				// A field that holds a number rightly refuses words: type another number.
				const current = await field.evaluate(
					(e) => (e as HTMLInputElement).value,
				);
				const text = /^\d+$/.test(current)
					? String(Number(current) + 1)
					: MARKER + i;
				const off = () =>
					this.page.evaluate(() =>
						window.__gallery
							.controls()
							.map((e) => window.__gallery.describe(e))
							.filter((d) => d.disabled),
					);
				await field.fill(text);
				await this.page.evaluate(() => window.__gallery.settle());
				const inside = after === "leaving and coming back" ? await off() : [];
				if (inside.length) {
					await field.evaluate((e) => (e as HTMLElement).blur());
					await this.page.evaluate(() => window.__gallery.settle());
					const still = new Set((await off()).map((d) => d.selector));
					for (const d of inside)
						if (!still.has(d.selector))
							await this.add(
								"needs-blur",
								d.selector,
								d.source,
								`stays off until "${target.name}" is left`,
							);
				}
				typed.push({ text, target });
			}
			await this.page.evaluate(() => window.__gallery.settle());
			const overlay = await this.page.evaluate(() => window.__gallery.overlay);
			if (after === "a project refresh") {
				if (!(await this.page.evaluate(() => window.__gallery.refresh())))
					continue;
				await this.page.evaluate(() => window.__gallery.settle());
			} else if (after === "a refused submit") {
				const before = await this.page.evaluate(() => {
					window.__gallery.fake.state = "reject";
					return window.__gallery.fake.calls.length;
				});
				await (await this.press(0, "fields")).press("Enter");
				await this.page.evaluate(() => window.__gallery.settle());
				const sent = await this.page.evaluate(
					(n) => window.__gallery.fake.calls.length > n,
					before,
				);
				// Not a form: nothing was submitted, so there is nothing to refuse.
				if (!sent) return;
			} else if (overlay) {
				const dialogs = await this.page.evaluate(() =>
					window.__gallery.dialogs(),
				);
				await this.page.press("Escape");
				await this.page.evaluate(() => window.__gallery.settle());
				// A question before leaving is the words surviving: answer "no" and they must still be there.
				if (
					(await this.page.evaluate(() => window.__gallery.dialogs())) > dialogs
				) {
					await this.page.press("Escape");
					await this.page.evaluate(() => window.__gallery.settle());
				}
			} else {
				// Leaving is a click elsewhere: the field loses focus. (`Bun.WebView` types a Tab into it instead.)
				await this.page.evaluate(() =>
					(document.activeElement as HTMLElement | null)?.blur(),
				);
				await this.page.evaluate(() => window.__gallery.settle());
				await this.page.evaluate(() => window.__gallery.remount());
				await this.page.evaluate(() => window.__gallery.settle());
			}
			if (
				overlay &&
				!(await this.page.evaluate(() => window.__gallery.dialogs()))
			) {
				await this.page.evaluate(() => window.__gallery.open());
				await this.page.evaluate(() => window.__gallery.settle());
			}
			for (const { text, target } of typed)
				if (!(await isKept(this.page, text, after === "a refused submit")))
					await this.add(
						"text-lost",
						target.selector,
						target.source,
						`typed text is gone after ${after}`,
					);
			await this.healthy(`after ${after}`);
		}
	}

	/** Ticks every box that can be; their names, or undefined when there is none. */
	private async tickAll(): Promise<string[] | undefined> {
		const boxes = await this.page.evaluate(() =>
			window.__gallery.controls().flatMap((e, i) => {
				const d = window.__gallery.describe(e);
				return d.check &&
					!d.disabled &&
					!(e as HTMLInputElement).checked &&
					e.ariaChecked !== "true"
					? [i]
					: [];
			}),
		);
		if (!boxes.length) return undefined;
		const names: string[] = [];
		for (const b of boxes) {
			const box = await this.press(b, "controls");
			names.push(
				(await box.evaluate((e) => window.__gallery.describe(e as Element)))
					.name,
			);
			await box.click(2000);
		}
		await this.page.evaluate(() => window.__gallery.settle());
		return names;
	}

	/** What one press did against the rules of a selection and of destruction. */
	private async judge(
		target: Target,
		dialogsBefore: number,
		after: {
			dialogs: number;
			undo: boolean;
			calls: {
				cmd: string;
				args?: Record<string, unknown>;
				destroys?: boolean;
			}[];
		},
		row: unknown,
		ticked: string[],
	) {
		if (ticked.length && after.dialogs > dialogsBefore) {
			const asked = await this.page.evaluate(() =>
				window.__gallery.dialogText(),
			);
			const missing = ticked.filter((n) => n && !asked.includes(n));
			if (missing.length)
				await this.add(
					"unnamed",
					target.selector,
					target.source,
					`it asks without naming what was ticked: ${missing.join(", ")}`,
				);
		}
		if (row && ticked.length && after.dialogs < dialogsBefore)
			await this.add(
				"ticks-lost",
				target.selector,
				target.source,
				"one row's button closed the ticked list",
			);
		if (!after.undo && after.dialogs <= dialogsBefore)
			for (const call of after.calls)
				if (call.destroys || destructive(call.cmd, call.args))
					await this.add(
						"destructive",
						target.selector,
						target.source,
						`${call.cmd} ran on one press, with no question and no Undo`,
					);
	}

	private dead(target: { selector: string; source: string }, why: string) {
		return this.add("dead-control", target.selector, target.source, why);
	}

	/** Rules 4 and 5: every control does something, and none destroys without a question or an Undo. */
	private async controls() {
		await this.fresh();
		const count = await this.page.evaluate(
			() => window.__gallery.controls().length,
		);
		let dirty = false;
		for (let i = 0; i < count; i++) {
			if (dirty) await this.fresh();
			dirty = false;
			let element = await this.press(i, "controls");
			if (!element) continue;
			let target = await element.evaluate((e) =>
				window.__gallery.describe(e as Element),
			);
			const key = `${target.selector}|${target.source}`;
			if (target.chosen || (this.state === "narrow" && this.pressed.has(key)))
				continue;
			// What acts on a selection is off until ticked, and a row's button must keep the others' ticks.
			const row = await element.evaluate((e) =>
				window.__gallery.rowAction(e as Element),
			);
			let ticked: string[] = [];
			if (target.disabled || row) {
				const names = await this.tickAll();
				if (!names && !row) continue;
				ticked = names ?? [];
				if (names) {
					dirty = true;
					element = await this.press(i, "controls");
					target = await element.evaluate((e) =>
						window.__gallery.describe(e as Element),
					);
				}
				if (target.disabled) continue;
			}
			const before = await this.page.evaluate(() => ({
				page: window.__gallery.signature(),
				calls: window.__gallery.fake.calls.length,
				dialogs: window.__gallery.dialogs(),
				toast: window.__gallery.toasts(),
			}));
			try {
				await this.answered(target, () => element.click(2000));
			} catch (e) {
				if (e instanceof Frozen) throw e;
				await this.dead(
					target,
					`cannot be pressed: ${String(e).split("\n")[0]}`,
				);
				dirty = true;
				continue;
			}
			await this.page.evaluate(() => window.__gallery.settle());
			const read = () =>
				this.page.evaluate((from) => {
					const g = window.__gallery;
					const toast = g.toasts();
					return {
						page: g.signature(),
						calls: g.fake.calls.slice(from),
						dialogs: g.dialogs(),
						undo: /\b(Undo|Desfazer)\b/.test(toast),
						toast,
					};
				}, before.calls);
			const still = (now: Awaited<ReturnType<typeof read>>) =>
				!now.calls.length &&
				now.page === before.page &&
				now.toast === before.toast;
			let after = await read();
			// A lazy part may be on its way on a busy machine: nothing is called dead before a second of quiet.
			if (still(after)) {
				await this.page.evaluate(() => window.__gallery.settle(1000));
				after = await read();
			}
			await this.judge(target, before.dialogs, after, row, ticked);
			if (still(after))
				await this.dead(
					target,
					"pressing it changes nothing and calls nothing",
				);
			else {
				dirty = true;
				this.pressed.add(key);
			}
			await this.healthy(target.selector);
		}
	}
}

function limiter(size: number) {
	let free = size;
	const waiting: (() => void)[] = [];
	return async <T>(job: () => Promise<T>): Promise<T> => {
		if (free) free--;
		else {
			const turn = Promise.withResolvers<void>();
			waiting.push(turn.resolve);
			await turn.promise;
		}
		try {
			return await job();
		} finally {
			const next = waiting.shift();
			if (next) next();
			else free++;
		}
	};
}

/** The rules on their fixtures (`fixtures.ts`): what went wrong, if anything, and whether this is a Retina screen. */
async function selfTest(
	browser: Browser,
	base: string,
): Promise<{ failed: string[]; retina: boolean }> {
	const tab = await browser.open(WIDE);
	await tab.goto(`${base}?fixtures`);
	await tab.waitForGlobal("__fixtures", 60_000);
	const failed: string[] = [];
	for (const { rule, fault, clean, then } of FIXTURES)
		for (const [kind, html, want] of [
			["fault", fault, rule],
			["clean twin", clean, ""],
		] as const) {
			// Each pair on a page of its own: the order things arrive in is part of the fixture.
			await tab.goto(`${base}?fixtures`);
			await tab.waitForGlobal("__fixtures", 60_000);
			const found = await tab.evaluate(
				([html, then]) => window.__fixtures(html, then),
				[html, then ?? ""] as const,
			);
			const rules = [...new Set(found.map((f) => f.rule))].join();
			if (rules !== want)
				failed.push(
					`rule ${rule}: its ${kind} reads "${rules}", not "${want}" ${found.map((f) => f.detail).join("; ")}`,
				);
		}
	const retina = await tab.evaluate(() => devicePixelRatio >= 2);
	await tab.close();
	return { failed, retina };
}

interface SceneResult {
	findings: Finding[];
	failed: string[];
}

async function runScene(
	browser: Browser,
	base: string,
	scene: string,
	page: ReturnType<typeof limiter>,
): Promise<SceneResult> {
	mkdirSync(join(out, scene), { recursive: true });
	const pressed = new Set<string>();
	const english = new Set<string>();
	const findings: Finding[] = [];
	const unmocked = new Set<string>();
	const failed: string[] = [];
	const one = (state: State) =>
		page(async () => {
			const at = Date.now();
			// Now and then WebKit stops answering, all its pages at once, on a loaded machine: that says nothing about the
			// scene, so the state is asked again on a new page. A press that freezes the page is `Frozen`, not this.
			for (let attempt = 1; ; attempt++) {
				let tab: Tab | undefined;
				let run: Run | undefined;
				let silent = false;
				try {
					tab = await browser.open(state === "narrow" ? NARROW : WIDE);
					run = new Run(tab, base, scene, state, pressed, english);
					await run.run();
				} catch (e) {
					const why = String(e).split("\n")[0];
					silent = attempt < ATTEMPTS && /did not (answer|appear)/.test(why);
					if (silent)
						console.error(`${scene} · ${state}: ${why}; asking again`);
					else if (e instanceof Frozen) run!.frozen(e.target);
					else
						failed.push(
							`${scene} · ${state}: ${why} ${run?.errors.join(" ").slice(0, 300) ?? ""}`,
						);
				}
				// A dead browser has nothing to close, and its failure is already said.
				await tab?.close().catch(() => {});
				if (silent) continue;
				findings.push(...(run?.findings ?? []));
				for (const c of run?.unmocked ?? []) unmocked.add(c);
				break;
			}
			if (process.env.GALLERY_TIMES)
				console.error(`${scene} ${state} ${Date.now() - at} ms`);
		});
	// `happy` first: the other states skip what it already pressed.
	await one("happy");
	await Promise.all(STATES.filter((s) => s !== "happy").map(one));
	findings.sort(
		(a, b) =>
			STATES.indexOf(a.state) - STATES.indexOf(b.state) ||
			`${a.rule}${a.source}${a.selector}`.localeCompare(
				`${b.rule}${b.source}${b.selector}`,
			),
	);
	// The same element in another language is the same fault: the first state speaks, and names the others.
	const seen = new Map<string, Finding>();
	const once = findings.filter((f) => {
		if (!LAYOUT_RULES.has(f.rule)) return true;
		const key = `${f.rule}|${f.source}|${f.selector.split(" ")[0]}`;
		const first = seen.get(key);
		if (!first) seen.set(key, f);
		else if (first.state !== f.state && !first.detail.includes(` ${f.state}`))
			first.detail += ` (also ${f.state})`;
		return !first;
	});
	for (const c of unmocked)
		failed.push(
			`${scene}: no answer for the command ${c}; add it to the scene's backend`,
		);
	return { findings: once, failed };
}

/** The scenes this run is for: the named ones, the ones the change touches, one shard of them. */
function pickScenes(
	positionals: string[],
	values: { changed?: boolean; shard?: string },
): string[] {
	const all = readdirSync(join(import.meta.dirname, "scenes"))
		.filter((f) => f !== "common.ts" && f.endsWith(".ts"))
		.map((f) => f.slice(0, -3))
		.sort();
	const unknown = positionals.filter((p) => !all.includes(p));
	if (unknown.length)
		throw new Error(
			`no such scene: ${unknown.join(", ")} (there are: ${all.join(", ")})`,
		);
	let scenes = positionals.length ? positionals : all;
	// In CI the merge's first parent, locally where the branch left `origin/main`; no base (main) means everything.
	const base = values.changed ? resolveBase(repo) : undefined;
	if (base) scenes = changedScenes(app, repo, scenes, base.touched);
	if (values.shard) {
		const [i, n] = values.shard.split("/").map(Number);
		if (!(i >= 1 && i <= n))
			throw new Error(`--shard wants i/n, like 1/3, not ${values.shard}`);
		scenes = scenes.filter((_, at) => at % n === i - 1);
	}
	return scenes;
}

async function main() {
	const { values, positionals } = parseArgs({
		args: process.argv.slice(2),
		options: {
			changed: { type: "boolean" },
			json: { type: "boolean" },
			"dry-run": { type: "boolean" },
			"no-waivers": { type: "boolean" },
			shard: { type: "string" },
			resume: { type: "boolean" },
		},
		allowPositionals: true,
	});
	const scenes = pickScenes(positionals, values);
	if (values["dry-run"]) {
		console.log(
			values.json
				? JSON.stringify({ scenes, states: STATES })
				: scenes.join("\n") || "no scene to run",
		);
		return 0;
	}

	// The pictures of other scenes stay: another run in this checkout may be writing them.
	if (!values.resume && !positionals.length && !values.shard && !values.changed)
		rmSync(out, { recursive: true, force: true });
	mkdirSync(out, { recursive: true });
	const findings: Finding[] = [];
	const failed: string[] = [];
	let retina = true;
	const started = Date.now();
	if (scenes.length) {
		const { base, close } = await serve();
		const browser = await launch();
		try {
			const self = await selfTest(browser, base);
			failed.push(...self.failed);
			retina = self.retina;
			const page = limiter(PARALLEL);
			const key = pageKey([SITE, import.meta.dirname]);
			const left = values.resume ? notPassed(out, scenes, key) : scenes;
			let ended = 0;
			const judged = async (scene: string) => {
				rmSync(join(out, scene), { recursive: true, force: true });
				const r = await runScene(browser, base, scene, page);
				if (!(r.findings.length + r.failed.length)) recordPass(out, scene, key);
				console.error(
					`${++ended}/${left.length} ${scene}: ${verdict(r, { waive: !values["no-waivers"], retina })}`,
				);
				return r;
			};
			for (const r of await Promise.all(left.map(judged))) {
				findings.push(...r.findings);
				failed.push(...r.failed);
			}
		} finally {
			await browser.close();
			await close();
		}
	}
	const { open, waived } = applyWaivers(
		findings,
		scenes,
		{ waive: !values["no-waivers"], retina },
		failed,
	);
	const status = failed.length ? 2 : open.length ? 1 : 0;
	const seconds = Math.round((Date.now() - started) / 1000);
	const report = { status, seconds, scenes, findings: open, waived, failed };
	writeFileSync(
		join(out, "report.json"),
		`${JSON.stringify(report, null, "\t")}\n`,
	);
	if (values.json) console.log(JSON.stringify(report));
	else {
		for (const f of open)
			console.log(
				`${f.scene} · ${f.state} · ${f.rule}  ${f.selector}  ${f.source}\n    ${f.detail}`,
			);
		for (const f of failed) console.log(`could not run: ${f}`);
		console.log(
			`${open.length} finding(s), ${waived.length} waived; report and pictures in apps/desktop/ui-out`,
		);
	}
	return status;
}

process.exit(
	await main().catch((e) => {
		console.error(
			`ui:check could not run: ${e instanceof Error ? e.message : e}`,
		);
		return 2;
	}),
);
