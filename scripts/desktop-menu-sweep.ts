#!/usr/bin/env bun
/**
 * Opens every menu, select, popover and context menu of Atlas Desktop and clicks every button, in a real webview, and
 * FAILS on what a user would call broken (#1438): a control that does nothing, a layer that is not painted, that is off
 * screen or away from what opened it, that Escape does not close, or an error in the page. happy-dom sees none of this.
 *
 *   ATLAS_DEBUG_SOCK=<agent instance> bun scripts/desktop-menu-sweep.ts [--out DIR] [--only REGEX]
 *   ATLAS_BIN=target/debug/atlas bun scripts/desktop-menu-sweep.ts --start      # its own agent instance (CI, Linux)
 *
 * It only ever talks to an agent instance. `report.md` in --out has one row per control.
 */
import { $ } from "bun";
import {
	copyFileSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { inflateSync } from "node:zlib";

const arg = (name: string) => {
	const i = process.argv.indexOf(name);
	return i < 0 ? undefined : process.argv[i + 1];
};
const out = arg("--out") ?? "menu-sweep-out";
const only = new RegExp(arg("--only") ?? ".");
const atlas =
	process.env.ATLAS_BIN ??
	join(import.meta.dir, "..", "target", "debug", "atlas");
const own = process.argv.includes("--start");
const name = `sweep-${process.pid}`;
mkdirSync(out, { recursive: true });

if (own) {
	// A killed or failing run must not leave its app behind.
	const stop = () =>
		Bun.spawnSync([atlas, "desktop", "--agent", "--stop", "--name", name]);
	process.on("exit", stop);
	for (const signal of ["SIGINT", "SIGTERM"] as const)
		process.on(signal, () => process.exit(1));
	const started = await $`${atlas} desktop --agent --name ${name}`.text();
	process.env.ATLAS_DEBUG_SOCK = /ATLAS_DEBUG_SOCK=(\S+)/.exec(started)![1];
}
if (!process.env.ATLAS_DEBUG_SOCK)
	throw new Error("set ATLAS_DEBUG_SOCK to an agent instance, or pass --start");
$.env(process.env);

/** Runs an async function body in the page and returns its JSON result. */
async function page<T>(body: string): Promise<T> {
	const r = await $`${atlas} desktop debug eval ${body}`.quiet().nothrow();
	const text = r.stdout.toString().trim();
	if (r.exitCode !== 0) throw new Error(r.stderr.toString().trim() || text);
	return (text ? JSON.parse(text) : null) as T;
}
const call = <T>(fn: string, ...args: unknown[]) =>
	page<T>(`return window.__sweep.${fn}(...${JSON.stringify(args)})`);

/** Time for the app to react to an input before it is judged. */
const SETTLE_MS = 250;

/** Does it, waits, and says what happened. */
async function doing(fn: "act" | "item", ...args: unknown[]): Promise<Effect> {
	const did = await call<{ missing?: boolean; at: number[] }>(fn, ...args);
	if (did.missing) return did as Effect;
	await Bun.sleep(SETTLE_MS);
	let seen = await call<Effect>("effect");
	if (!seen.changed && !seen.layer) {
		// Work that goes to disk or a subprocess first (installing an integration) takes longer to show.
		await Bun.sleep(3000);
		seen = await call<Effect>("effect");
	}
	return { ...did, ...seen };
}

/** The page side. Controls are found again by (kind, label, nth): a screen is rebuilt before each one is used. */
const PAGE = String.raw`
const style = document.createElement("style");
// A locked or occluded display runs no animation frames: an entrance animation would rest at opacity 0.
// Row buttons that show under the pointer are shown: a real right-click or click has the pointer on the row.
style.textContent = "*,*::before,*::after{animation:none!important;transition:none!important} .hover-btn{display:inline-flex!important}";
document.head.append(style);
const visible = (el) => {
	const r = el.getBoundingClientRect();
	return r.width > 0 && r.height > 0 && r.right > 0 && r.bottom > 0 && r.left < innerWidth && r.top < innerHeight
		&& el.checkVisibility({ visibilityProperty: true }) && !el.closest("[inert], [aria-hidden=true]");
};
const EMPTY = "file tree, empty area";
const label = (el) => el.matches(".explorer .list") ? EMPTY : (el.getAttribute("aria-label") || el.getAttribute("title") || el.textContent || el.className || el.tagName)
	.toString().trim().replace(/\s+/g, " ").slice(0, 60);
const POPUP = "[aria-haspopup]";
const CONTEXT = "[data-rel], .explorer .list, .project[role=button], [data-tour=spaces] [role=tab]";
const ICON = "button:not([aria-haspopup]):not([disabled]):not([role=menuitem]), [role=button]:not([aria-haspopup]):not([aria-disabled=true]), [role=tab], [role=switch], [role=checkbox]";
const root = () => document.querySelector("dialog[open]") ?? document;
// A tooltip opens under the pointer, not on a click. A breadcrumb goes to where you already are on the screens swept.
const all = (kind) => [...root().querySelectorAll(kind === "context" ? CONTEXT : kind === "popup" ? POPUP : ICON)]
	.filter((el) => visible(el) && !el.matches(":disabled, .ca-tooltip__trigger") && !el.closest(".crumbs"));
const find = (c) => all(c.kind).filter((el) => label(el) === c.label)[c.nth];
const list = () => {
	const found = [];
	for (const kind of ["popup", "context", "button"]) {
		const seen = {};
		for (const el of all(kind)) {
			// Already on: pressing the chosen tab or segment again is meant to do nothing.
			if (kind === "button" && el.matches("[aria-selected=true], [aria-current]:not([aria-current=false]), [data-state=active], [aria-checked=true][role=radio], .project.current")) continue;
			const l = label(el);
			const nth = seen[l] ?? 0;
			seen[l] = nth + 1;
			// Shift+F10 is the tree rows' own key: elsewhere the webview turns it into a right-click itself.
			found.push({ kind, label: l, nth, row: el.matches("[data-rel]") });
		}
	}
	return found;
};
const LAYERS = ".ca-floating[data-state=open], dialog[open], [role=menu], [role=listbox]";
const layers = () => [...document.querySelectorAll(LAYERS)].filter((el) => el.getBoundingClientRect().width > 0 && el.dataset.state !== "closed");
let before = new Set();
let mutations = 0;
const observer = new MutationObserver((l) => (mutations += l.length));
// No timer in the page: a locked or occluded display throttles them to one a second. The driver does the waiting.
let focused = null;
let changes = 0;
// A switch or checkbox changes a property, which no MutationObserver sees.
document.addEventListener("change", () => changes++, true);
const watch = () => {
	observer.disconnect();
	changes = 0;
	focused = document.activeElement;
	before = new Set(layers());
	mutations = 0;
	observer.observe(document.documentElement, { subtree: true, childList: true, attributes: true, characterData: true });
};
/** What happened since watch(): the new layer, if any, and whether anything at all changed. */
const effect = () => {
	mutations += observer.takeRecords().length;
	const layer = layers().find((el) => !before.has(el));
	const r = layer?.getBoundingClientRect();
	return {
		changed: mutations > 0 || changes > 0 || document.activeElement !== focused,
		layer: layer ? {
			role: layer.getAttribute("role") ?? layer.tagName.toLowerCase(),
			rect: [r.x, r.y, r.width, r.height],
			items: [...layer.querySelectorAll("[role=menuitem]:not([aria-disabled=true]), [role=menuitemcheckbox], [role=menuitemradio], [role=option]")]
				.map(label),
		} : null,
		view: [innerWidth, innerHeight],
	};
};
const act = (c, how) => {
	const el = find(c);
	// Gone, or disabled by the control used before it (a switch that turns its neighbours off).
	if (!el) return { missing: true };
	el.scrollIntoView({ block: "nearest" });
	watch();
	const r = el.getBoundingClientRect();
	let at = [r.x, r.y, r.width, r.height];
	if (how === "context") {
		// A real right-click has the pointer on the row, which shows its hover-only controls; focus does the same.
		if (el.hasAttribute("tabindex")) el.focus({ preventScroll: true });
		const x = Math.round(r.x + Math.min(60, r.width / 2)), y = Math.round(c.label === EMPTY ? r.bottom - 20 : r.y + r.height / 2);
		at = [x, y, 0, 0];
		el.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 2 }));
	} else if (how === "keyboard") {
		el.focus();
		el.dispatchEvent(new KeyboardEvent("keydown", { key: "F10", shiftKey: true, bubbles: true, cancelable: true }));
	} else el.click();
	return { at };
};
const item = (text) => {
	const layer = layers().find((el) => !before.has(el)) ?? layers().at(-1);
	const el = [...(layer?.querySelectorAll("[role^=menuitem], [role=option]") ?? [])].find((e) => label(e) === text);
	if (!el) return { missing: true };
	watch();
	el.click();
	return {};
};
const escape = () => (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
const gone = () => layers().every((el) => before.has(el));
// Hides the new layer (or puts it back) without closing it, to see what it alone puts on screen.
const hide = (on) => { for (const el of layers()) if (!before.has(el)) el.style.setProperty("opacity", on ? "0" : "1", "important"); };
// A patch of a known colour, above everything: a capture that does not show the current one is an old frame.
const mark = document.createElement("div");
mark.setAttribute("popover", "manual");
mark.style.cssText = "position:fixed;margin:0;border:0;padding:0;width:6px;height:6px;inset:auto";
const stamp = async (x, y, colour) => {
	if (mark.matches(":popover-open")) mark.hidePopover();
	Object.assign(mark.style, { left: x + "px", top: y + "px", background: colour });
	if (!mark.isConnected) document.body.append(mark);
	mark.showPopover();
	// Two frames, where the display draws them (a locked Mac does not; its snapshot renders anyway).
	await Promise.race([
		new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
		new Promise((r) => setTimeout(r, 1000)),
	]);
};
const unstamp = () => mark.remove();
window.__sweep = { list, act, item, effect, escape, gone, hide, stamp, unstamp };
return true;
`;

/** Decodes an 8-bit RGB(A) PNG, as `debug shot` writes. */
function pixels(path: string) {
	const d = Buffer.from(require("node:fs").readFileSync(path));
	let width = 0;
	let height = 0;
	let bpp = 4;
	const idat: Buffer[] = [];
	for (let i = 8; i < d.length;) {
		const n = d.readUInt32BE(i);
		const type = d.toString("latin1", i + 4, i + 8);
		const chunk = d.subarray(i + 8, i + 8 + n);
		if (type === "IHDR") {
			width = chunk.readUInt32BE(0);
			height = chunk.readUInt32BE(4);
			bpp = chunk[9] === 2 ? 3 : 4;
		} else if (type === "IDAT") idat.push(chunk);
		i += 12 + n;
	}
	const raw = inflateSync(Buffer.concat(idat));
	const stride = width * bpp;
	const px = new Uint8Array(stride * height);
	for (let y = 0, j = 0; y < height; y++) {
		const filter = raw[j++];
		for (let x = 0; x < stride; x++, j++) {
			const k = y * stride + x;
			const a = x >= bpp ? px[k - bpp] : 0;
			const b = y ? px[k - stride] : 0;
			const c = x >= bpp && y ? px[k - stride - bpp] : 0;
			const p = a + b - c;
			const pa = Math.abs(p - a);
			const pb = Math.abs(p - b);
			const pc = Math.abs(p - c);
			const add =
				filter === 1
					? a
					: filter === 2
						? b
						: filter === 3
							? (a + b) >> 1
							: filter === 4
								? pa <= pb && pa <= pc
									? a
									: pb <= pc
										? b
										: c
								: 0;
			px[k] = raw[j] + add;
		}
	}
	return px;
}

const shots = mkdtempSync(join(tmpdir(), "atlas-sweep-"));
async function shot(rect: number[], file: string) {
	// Linux shots are the compositor's last frame: what just changed needs one to be drawn.
	await Bun.sleep(SETTLE_MS);
	await $`${atlas} desktop debug shot ${file} --rect ${rect.map(Math.round).join(",")}`.quiet();
	return pixels(file);
}
/** Share of the sampled bytes that differ between two shots of the same rect. */
function differs(a: Uint8Array, b: Uint8Array) {
	let n = 0;
	let total = 0;
	for (let i = 0; i < a.length; i += 7, total++)
		if (Math.abs(a[i] - b[i]) > 6) n++;
	return n / total;
}

interface Control {
	kind: "popup" | "context" | "button";
	label: string;
	nth: number;
	row: boolean;
}
interface Effect {
	missing?: boolean;
	at: number[];
	changed: boolean;
	layer: { role: string; rect: number[]; items: string[] } | null;
	view: number[];
}

// A git project of its own, with one changed file, so the file tree and Source Control have something to act on.
const project = mkdtempSync(join(tmpdir(), "atlas-sweep-project-"));
await $`mkdir -p ${project}/src ${project}/docs`;
writeFileSync(join(project, "README.md"), "# sweep\n");
writeFileSync(join(project, "src", "a.ts"), "export const a = 1;\n");
writeFileSync(join(project, "docs", "x.md"), "x\n");
await $`git -C ${project} init -q && git -C ${project} add -A && git -C ${project} -c user.name=sweep -c user.email=sweep@localhost commit -qm init`;
writeFileSync(join(project, "src", "a.ts"), "export const a = 2;\n");

await page(
	`return await window.__TAURI_INTERNALS__.invoke("locale_set", { tag: "en" })`,
);
// A second project: the strip of project dots under the sidebar, and its menu, exist only with two or more.
const other = mkdtempSync(join(tmpdir(), "atlas-sweep-other-"));
// Its own repository: a bare folder under a temp directory with a stray package.json is taken for that one.
writeFileSync(join(other, "README.md"), "# other\n");
await $`git -C ${other} init -q`;
for (const root of [other, project])
	await page(
		`await window.__TAURI_INTERNALS__.invoke("projects_add", { root: ${JSON.stringify(root)} }); return true`,
	);

const workbench = (panel: string) => `
	const a = window.__atlas; a.updates.open = false; a.ws.view = "worktree";
	await a.shell.switchTo(a.shell.spaces.find((s) => s.name === ${JSON.stringify(basename(project))}).id);
	a.docks.zoomed = false; a.docks.left = true; a.docks.sidebar = true; a.docks.bottom = false; a.docks.right = false;
	a.docks.leftPanel = ${JSON.stringify(panel)};`;
const view = (v: string) =>
	`const a = window.__atlas; a.updates.open = false; a.docks.sidebar = true; a.ws.view = ${JSON.stringify(v)};`;
const SCREENS: [string, string, number?][] = [
	["explorer", workbench("explorer")],
	["source control", workbench("git")],
	["search", workbench("search")],
	["agents", view("agents")],
	[
		"crew",
		`const a = window.__atlas; a.updates.open = false; a.ws.appMode = "crew";`,
	],
	// The narrow window: only what opens a layer, where it can run off the edge.
	["explorer 900px", workbench("explorer"), 900],
	[
		"settings/general 900px",
		`const a = window.__atlas; a.ws.view = "worktree"; a.updates.show("general");`,
		900,
	],
	["dashboard", view("dashboard")],
	...[
		"general",
		"appearance",
		"notifications",
		"capture",
		"keyboard",
		"help",
		"workspaces",
		"editor",
		"terminal",
		"git",
		"agents",
		"integrations",
		"crew",
	].map((id): [string, string] => [
		`settings/${id}`,
		`const a = window.__atlas; a.ws.view = "worktree"; a.updates.show(${JSON.stringify(id)});`,
	]),
];

/** A fresh page with the sweep's side installed. The app restores its screen from disk, so this is cheap. */
async function fresh() {
	await page(`setTimeout(() => location.reload(), 0); return true`);
	for (let i = 0; ; i++) {
		await Bun.sleep(SETTLE_MS);
		const ready = await page<boolean>(
			`return !window.__sweep && !!window.__atlas?.shell?.spaces?.length`,
		).catch(() => false);
		if (ready) break;
		if (i > 80) throw new Error("the page did not come back from a reload");
	}
	await page(PAGE);
}

/** Puts a screen up on a clean page, so one control's dialog, menu or edit never reaches the next. */
async function open(setup: string) {
	// Clean state, so a failing row reproduces alone with --only: the files, the tabs and their terminals.
	for (const root of [project, other])
		await $`git -C ${root} reset -q --hard && git -C ${root} clean -qfdx`;
	writeFileSync(join(project, "src", "a.ts"), "export const a = 2;\n");
	await page(`const a = window.__atlas; if (!a) return false;
		a.updates.open = false; a.ws.appMode = "ide"; a.ws.view = "dashboard";
		await new Promise((r) => setTimeout(r, 0));
		for (const id of Object.keys(a.ws.doc.tabs)) a.ws.closeTab(id, true, true);
		Object.assign(a.ws.doc, { tabs: {}, groups: [], layouts: {}, focusedGroup: {}, bottomGroup: {}, closed: {} });
		return true`).catch(() => false);
	await Bun.sleep(SETTLE_MS);
	// A language picked by the control before this one would rename every control.
	await page(
		`return await window.__TAURI_INTERNALS__.invoke("locale_set", { tag: "en" })`,
	);
	await fresh();
	await page(`${setup} return true`);
	await Bun.sleep(SETTLE_MS);
}

const rows: {
	screen: string;
	control: string;
	expected: string;
	got: string;
	ok: boolean;
}[] = [];
/** The last page log line already judged. */
let seq = 0;
const row = async (
	screen: string,
	control: string,
	expected: string,
	problems: string[],
) => {
	const log =
		await $`${atlas} desktop debug logs --level error --since ${seq + 1}`
			.quiet()
			.text();
	for (const line of log.split("\n")) {
		const hit = /^(\d+) \S+ \[error\] (.*)/.exec(line);
		if (!hit) continue;
		seq = Number(hit[1]);
		// An agent instance refuses to open apps and pickers: the control did ask for one, so it works.
		if (line.includes("an agent instance"))
			problems = problems.filter((p) => p !== "nothing happens");
		else if (!line.includes("ResizeObserver loop"))
			problems.push(`error: ${hit[2].slice(0, 200)}`);
	}
	const got = [...new Set(problems)].join("; ");
	rows.push({
		screen,
		control,
		expected,
		got: got || "as expected",
		ok: !problems.length,
	});
	const png = join(out, `fail-${rows.length}.png`);
	if (problems.length && !existsSync(png))
		await $`${atlas} desktop debug shot ${png}`.quiet().nothrow();
	if (problems.length)
		console.log(`FAIL ${screen} · ${control}: ${problems.join("; ")}`);
};

/** A layer a user can see and use: painted, inside the window, next to what opened it, gone on Escape. */
async function inspect(e: Effect, evidence: string): Promise<string[]> {
	const problems: string[] = [];
	const [x, y, w, h] = e.layer!.rect;
	const [vw, vh] = e.view;
	if (x < -1 || y < -1 || x + w > vw + 1 || y + h > vh + 1)
		problems.push(`off screen (${e.layer!.rect.map(Math.round)})`);
	const [ax, ay, aw, ah] = e.at;
	const gap = Math.hypot(
		Math.max(0, x - (ax + aw), ax - (x + w)),
		Math.max(0, y - (ay + ah), ay - (y + h)),
	);
	if (e.layer!.role !== "dialog" && gap > 24)
		problems.push(`${Math.round(gap)} px away from what opened it`);
	const inner = [
		Math.max(0, x + 2),
		Math.max(0, y + 2),
		Math.min(w - 4, vw - x - 2),
		Math.min(h - 4, vh - y - 2),
	].map(Math.round);
	if (inner[2] >= 6 && inner[3] >= 6) {
		const capture = async (
			name: "shown" | "hidden",
			colour: string,
			green: boolean,
		) => {
			await call("stamp", inner[0], inner[1], colour);
			const px = await shot(inner, join(shots, `${name}.png`));
			if (px[1] > 180 !== green || px[0] > 180 === green)
				problems.push(
					`the ${name} capture is an old frame (marker ${px.slice(0, 3)})`,
				);
			return px;
		};
		// Painted: hiding the layer changes what is on screen where it says it is.
		const shown = await capture("shown", "#00ff00", true);
		await call("hide", true);
		const hidden = await capture("hidden", "#ff00ff", false);
		if (differs(shown, hidden) < 0.005)
			problems.push("open in the DOM but not painted");
		await call("hide", false);
		await call("unstamp");
	}
	// The evidence is of the layer as judged: before Escape.
	if (problems.length) {
		await $`${atlas} desktop debug shot ${evidence}.png`.quiet().nothrow();
		for (const name of ["shown", "hidden"])
			if (existsSync(join(shots, `${name}.png`)))
				copyFileSync(join(shots, `${name}.png`), `${evidence}-${name}.png`);
	}
	await call("escape");
	await Bun.sleep(SETTLE_MS);
	if (!(await call<boolean>("gone"))) problems.push("Escape does not close it");
	return problems;
}

await fresh();
const done = new Set<string>();
for (const [screen, setup, width] of SCREENS) {
	await $`${atlas} desktop debug resize ${width ?? 1280} 800`.quiet().nothrow();
	await open(setup);
	const controls = await call<Control[]>("list");
	for (const c of controls) {
		const title = `${c.kind} “${c.label}”${c.nth ? ` #${c.nth + 1}` : ""}`;
		// The chrome around a screen (sidebar, header) is the same everywhere: once is enough.
		const key = `${width ?? ""} ${title}`;
		if (
			(width && c.kind === "button") ||
			done.has(key) ||
			!only.test(`${screen} ${title}`)
		)
			continue;
		done.add(key);
		const ways: ("click" | "context" | "keyboard")[] =
			c.kind !== "context"
				? ["click"]
				: c.row
					? ["context", "keyboard"]
					: ["context"];
		// A control that wedges the page is a finding, not the end of the sweep.
		try {
			for (const how of ways) {
				await open(setup);
				const e = await doing("act", c, how);
				if (e.missing) continue;
				const control = how === "keyboard" ? `${title} (Shift+F10)` : title;
				if (c.kind === "button") {
					await row(
						screen,
						control,
						"does something",
						e.changed ? [] : ["nothing happens"],
					);
					continue;
				}
				if (!e.layer) {
					await row(screen, control, "opens a menu", ["no menu opens"]);
					continue;
				}
				const items = e.layer.items;
				const problems = await inspect(e, join(out, `fail-${rows.length + 1}`));
				await row(
					screen,
					control,
					`opens a ${e.layer.role} at the control`,
					problems,
				);
				if (how !== ways[0]) continue;
				for (const text of items) {
					const id = `${title} → ${text}`;
					if (width || done.has(id)) continue;
					done.add(id);
					await open(setup);
					await doing("act", c, how);
					let r = await doing("item", text);
					if (r.missing) {
						// Some rows arrive after the menu opens (installed agents).
						await Bun.sleep(1000);
						r = await doing("item", text);
					}
					await row(
						screen,
						id,
						"does something",
						r.missing
							? ["the item is gone on reopen"]
							: r.changed
								? []
								: ["nothing happens"],
					);
				}
			}
		} catch (error) {
			await row(screen, title, "answers", [
				String(error).split("\n")[0].slice(0, 200),
			]);
		}
	}
}

writeFileSync(
	join(out, "report.md"),
	`| screen | control | expected | got |\n|---|---|---|---|\n${rows.map((r) => `| ${r.screen} | ${r.control.replaceAll("|", "\\|")} | ${r.expected} | ${r.ok ? "" : "**"}${r.got.replaceAll("|", "\\|")}${r.ok ? "" : "**"} |`).join("\n")}\n`,
);
// An instance the caller keeps must not be left with a project whose folder is gone.
await page(`const i = window.__TAURI_INTERNALS__.invoke;
	for (const p of await i("projects_list")) if (${JSON.stringify([basename(project), basename(other)])}.some((n) => p.root.endsWith(n))) await i("projects_remove", { id: p.id });
	return true`);
rmSync(shots, { recursive: true, force: true });
for (const root of [project, other])
	rmSync(root, { recursive: true, force: true });
const failed = rows.filter((r) => !r.ok).length;
console.log(
	`${rows.length} checks, ${failed} failed; ${join(out, "report.md")}`,
);
process.exit(failed ? 1 : 0);
