/**
 * `bun run ui:see [scene] [steps...]`: opens one screen in headless WebKit over the fake backend, does the steps in the
 * order they were given and says what is on it. No window, no app instance, no script to write.
 *
 *   bun run ui:see                       the scenes there are
 *   bun run ui:see changes               what is on that screen
 *   bun run ui:see changes --click "Commit" --type "Message=fix: a" --press Enter --wait "Committed" --shot /tmp/a.png
 *
 * A step names a control or a field by the name a person or a screen reader gives it; a part of the name is enough when
 * only one has it, and `Name#2` is the second of two with the same one.
 * `--state` (`states.ts`), `--size 1280x800`, `--scheme light|dark`, `--json`.
 * Exit 0 done, 1 a step could not be done or the page reported an error, 2 could not run.
 */
import { mkdirSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { parseArgs } from "node:util";
import { createServer } from "vite";
import { launch, type Browser, type Tab } from "./browser.ts";
import type {} from "./main.ts";
import type { Target } from "./probe.ts";
import { NARROW, STATES, WIDE, type State } from "./states.ts";

export type Step =
	{ do: "click" | "press" | "wait" | "shot"; what: string } | { do: "type"; what: string; text: string };

export interface Plan {
	scene?: string;
	state: State;
	size: { width: number; height: number };
	scheme: "light" | "dark";
	json: boolean;
	steps: Step[];
}

const WAIT_MS = 10_000;
const LOAD_MS = 30_000;

function step(name: string, value: string): Step {
	if (name !== "type") return { do: name as "click", what: value };
	const at = value.indexOf("=");
	if (at < 1) throw new Error(`--type wants "Field=text", not "${value}"`);
	return { do: "type", what: value.slice(0, at), text: value.slice(at + 1) };
}

/** The command line; the steps keep the order they were typed in. */
export function plan(args: string[]): Plan {
	const many = { type: "string", multiple: true } as const;
	const steps = { click: many, type: many, press: many, wait: many, shot: many };
	const { values, positionals, tokens } = parseArgs({
		args,
		options: {
			...steps,
			state: { type: "string" },
			size: { type: "string" },
			scheme: { type: "string" },
			json: { type: "boolean" },
		},
		allowPositionals: true,
		tokens: true,
	});
	if (positionals.length > 1) throw new Error(`one scene at a time, not ${positionals.join(", ")}`);
	const state = (values.state ?? "happy") as State;
	if (!STATES.includes(state)) throw new Error(`no state "${state}" (there are: ${STATES.join(", ")})`);
	const scheme = values.scheme ?? "dark";
	if (scheme !== "light" && scheme !== "dark")
		throw new Error(`--scheme wants light or dark, not "${scheme}"`);
	let size = state === "narrow" ? NARROW : WIDE;
	if (values.size) {
		const [, width, height] = /^(\d+)x(\d+)$/.exec(values.size) ?? [];
		if (!width) throw new Error(`--size wants WIDTHxHEIGHT, like 1280x800, not "${values.size}"`);
		size = { width: Number(width), height: Number(height) };
	}
	return {
		scene: positionals[0],
		state,
		size,
		scheme,
		json: !!values.json,
		steps: tokens.flatMap((t) => (t.kind === "option" && t.name in steps ? [step(t.name, t.value!)] : [])),
	};
}

/** Which of the names on screen is meant. What cannot be told apart is refused with the names there are. */
export function pick(names: string[], wanted: string, kind: string): number {
	const named = (name: string) => {
		const where = (same: (n: string) => boolean) => names.flatMap((n, i) => (same(n) ? [i] : []));
		const exact = where((n) => n === name);
		return exact.length ? exact : where((n) => n.toLowerCase().includes(name.toLowerCase()));
	};
	let found = named(wanted);
	// Only when nothing is called that: "Open #12" may be a name.
	const [, name, nth] = found.length ? [] : (/^(.+)#(\d+)$/.exec(wanted) ?? []);
	if (nth) found = named(name).slice(Number(nth) - 1, Number(nth));
	if (found.length === 1) return found[0];
	const list = (all: string[]) => all.map((n) => `"${n}"`).join(", ") || "none";
	if (!found.length) throw new Error(`no ${kind} named "${wanted}"; on screen: ${list(names)}`);
	throw new Error(
		`${found.length} ${kind}s match "${wanted}": ${list(found.map((i) => names[i]))}; use the whole name, or "${wanted}#1" for the first`,
	);
}

async function locate(tab: Tab, all: "controls" | "fields", wanted: string) {
	const kind = all === "controls" ? "button" : "field";
	const there: Target[] = await tab.evaluate(
		(of) => window.__gallery[of]().map((e) => window.__gallery.describe(e)),
		all,
	);
	const index = pick(
		there.map((t) => t.name),
		wanted,
		kind,
	);
	if (there[index].disabled) throw new Error(`the ${kind} "${there[index].name}" is disabled`);
	const handle = await tab.element(({ of, at }) => window.__gallery[of]()[at], { of: all, at: index });
	if (!handle) throw new Error(`the ${kind} "${there[index].name}" left the page`);
	return handle;
}

async function act(tab: Tab, s: Step, waitMs: number) {
	if (s.do === "click") await (await locate(tab, "controls", s.what)).click();
	else if (s.do === "type") await (await locate(tab, "fields", s.what)).fill(s.text);
	else if (s.do === "press") await tab.press(s.what);
	else if (s.do === "wait") {
		const deadline = Date.now() + waitMs;
		while (!(await tab.evaluate((text) => document.body.innerText.includes(text), s.what))) {
			if (Date.now() > deadline) throw new Error(`"${s.what}" did not appear in ${waitMs / 1000} s`);
			await sleep(50);
		}
	} else {
		mkdirSync(dirname(resolve(s.what)), { recursive: true });
		return tab.screenshot(resolve(s.what));
	}
	await tab.evaluate(() => window.__gallery.settle());
}

export const say = (s: Step) => `--${s.do} "${s.what}${s.do === "type" ? `=${s.text}` : ""}"`;

/** Does the steps until one cannot be done: the ones after it would act on another screen than the one meant. */
export async function walk(tab: Tab, steps: Step[], waitMs = WAIT_MS): Promise<string | undefined> {
	for (const s of steps) {
		try {
			await act(tab, s, waitMs);
		} catch (e) {
			return `${say(s)}: ${e instanceof Error ? e.message : e}`;
		}
	}
}

/** What a person has in front of them, and what the page asked of the backend. */
const look = (tab: Tab, logged: string[]) =>
	tab.evaluate((errors) => {
		const g = window.__gallery;
		const short = ({ name, source, disabled, chosen }: Target) => ({ name, source, disabled, chosen });
		return {
			text: document.body.innerText.split("\n").filter((l) => l.trim()),
			buttons: g.controls().map((e) => short(g.describe(e))),
			fields: g.fields().map((e) => ({ ...short(g.describe(e)), value: (e as HTMLInputElement).value })),
			calls: g.fake.calls.map((c) => c.cmd),
			/** Commands the scene has no answer for: what the screen shows after one is the scene's hole, not the app's. */
			unanswered: g.fake.unmocked,
			errors: [...g.crashes, ...errors.filter((t) => t.trim() && !g.benign(t))],
		};
	}, logged);

/** The page, once it stands. A first run prepares the packages while it loads, and that load may be cut: one more. */
async function open(browser: Browser, url: string, size: Plan["size"], logged: string[]): Promise<Tab> {
	for (let attempt = 1; ; attempt++) {
		logged.length = 0;
		const tab = await browser.open(size);
		tab.onError((text) => void text.then((t) => logged.push(t)));
		try {
			await tab.goto(url);
			await tab.waitForGlobal("__gallery", LOAD_MS);
			await tab.evaluate(() => window.__gallery.settle());
			return tab;
		} catch (e) {
			await tab.close().catch(() => {});
			if (attempt === 2) throw new Error([e instanceof Error ? e.message : e, ...logged].join("\n"));
		}
	}
}

async function main(): Promise<number> {
	const p = plan(process.argv.slice(2));
	const scenes = readdirSync(join(import.meta.dirname, "scenes"))
		.filter((f) => f !== "common.ts" && f.endsWith(".ts"))
		.map((f) => f.slice(0, -3))
		.sort();
	if (!p.scene) {
		console.log(p.json ? JSON.stringify({ scenes, states: STATES }) : scenes.join("\n"));
		return 0;
	}
	if (!scenes.includes(p.scene)) {
		const near = scenes.filter((s) => s.includes(p.scene!));
		throw new Error(
			`no scene "${p.scene}" (${near.length ? "near" : "there are"}: ${(near.length ? near : scenes).join(", ")})`,
		);
	}

	const server = await createServer({
		configFile: join(import.meta.dirname, "vite.config.ts"),
		// Nothing reloads the page in the middle of the steps.
		server: { port: 0, hmr: false },
	});
	const browser = await launch();
	try {
		await server.listen();
		const url = `${server.resolvedUrls!.local[0]}gallery/?scene=${p.scene}&state=${p.state}&scheme=${p.scheme}`;
		const logged: string[] = [];
		const tab = await open(browser, url, p.size, logged);
		const failed = await walk(tab, p.steps);
		const seen = await look(tab, logged);
		let picture: string | undefined;
		if (failed) {
			picture = join(import.meta.dirname, "../ui-out/see-failed.png");
			mkdirSync(dirname(picture), { recursive: true });
			await tab.screenshot(picture).catch(() => (picture = undefined));
		}
		const status = failed || seen.errors.length || seen.unanswered.length ? 1 : 0;
		const pictures = p.steps.flatMap((s) => (s.do === "shot" ? [resolve(s.what)] : []));
		if (p.json) {
			console.log(
				JSON.stringify({ status, scene: p.scene, state: p.state, failed, picture, pictures, ...seen }),
			);
			return status;
		}
		const part = (title: string, rows: string[]) =>
			rows.length && console.log(`${title}\n  ${rows.join("\n  ")}`);
		const mark = (t: { name: string; source: string; disabled: boolean; chosen: boolean }, more = "") =>
			`"${t.name}"${more}${t.disabled ? " (disabled)" : ""}${t.chosen ? " (chosen)" : ""}  ${t.source}`;
		part("text", seen.text);
		part(
			"buttons",
			seen.buttons.map((b) => mark(b)),
		);
		part(
			"fields",
			seen.fields.map((f) => mark(f, ` = "${f.value}"`)),
		);
		part("asked the backend", seen.calls);
		part("the scene has no answer for", seen.unanswered);
		part("errors", seen.errors);
		if (failed) part("could not do", [failed, ...(picture ? [picture] : [])]);
		else part("pictures", pictures);
		return status;
	} finally {
		await browser.close();
		await server.close();
	}
}

if (import.meta.main)
	process.exit(
		await main().catch((e) => {
			console.error(`ui:see could not run: ${e instanceof Error ? e.message : e}`);
			return 2;
		}),
	);
