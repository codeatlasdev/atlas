// Atlas Crew capture runner. Embedded in atlas (`crew/capture/mod.rs`) and written next to the pinned
// browser on the crew server by `atlas crew browsers install`.
//
// stdin : one JSON spec {url, widths[], themes[], engines[], slow_network, full_page, steps[], dom?, checks?, proxy?, sandbox?, firewalled?, out_dir}
// With `proxy` (an isolated crewmate's capture) the browsers connect ONLY through that proxy, which refuses private
// networks and other crewmates' servers for every request of the page and every hop of a redirect (`crew/capture/guard.rs`).
// Each engine first proves it really sends loopback through it (`proxyIsUsed`); one that does not is not used.
// With `sandbox` (the runner runs as the crewmate, `crew/capture/runas.rs`) Chromium is launched with its own sandbox on; when
// the kernel does not let this user start one (user namespaces off or restricted) it is launched without, and the report
// says so: `sandbox: {chromium: true|false}`.
// stdout: one JSON report {shots: [{engine, width, theme, path, dom?, findings?} | {engine, width, theme, error}], sandbox: {...}}
// on a line of its own, the last: through the spawn helper stderr is merged into stdout.
// With `dom: true` every cell also writes `<engine>-<width>px-<theme>.dom.json` next to the PNG: the
// element boxes of the page (see `collectDom`), which the `locate` tool ranks.
// With `checks: true` every cell also writes `<engine>-<width>px-<theme>.findings.json`: the UI
// detectors' findings (`detectors.mjs`, a temporary stand-in for ui#1290; an empty list is a pass).
// Exit 0 whenever a report was printed (a failed cell is an `error` entry, not a crash); the
// caller checks that every requested combination is present. Anything else goes to stderr.

import { mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { launch } from "./browser.mjs";
import { detect, observeShifts } from "./detectors.mjs";

/** How each engine is started, from the files installed next to this one. */
const ENGINES = {
	chromium: (args, timeout) => launch(join(import.meta.dirname, "browser", "chrome-headless-shell"), { args, timeout }),
};

const SLOW_DELAY_MS = 400; // per request: a poor mobile connection
const NAV_TIMEOUT_MS = 30_000;
const STEP_TIMEOUT_MS = 10_000;
/** What Chromium prints when this user cannot start its sandbox (and nothing else it may die of). */
const NO_SANDBOX = /No usable sandbox|Failed to move to new namespace|SUID sandbox helper|Running as root without --no-sandbox|sandbox[^\n]*Operation not permitted|namespace[^\n]*Operation not permitted/i;

async function readStdin() {
	const chunks = [];
	for await (const c of process.stdin) chunks.push(c);
	return Buffer.concat(chunks).toString("utf8");
}

async function runStep(page, step, timeout) {
	switch (step.do) {
		case "click":
			return page.click(step.selector, timeout);
		case "fill":
			return page.fill(step.selector, step.text, timeout);
		case "press":
			return page.keyboard.press(step.key);
		case "wait_for":
			return page.waitForSelector(step.selector, timeout);
		case "wait_ms":
			return new Promise((r) => setTimeout(r, Math.min(step.ms, 10_000)));
		default:
			throw new Error(`unknown step: ${step.do}`);
	}
}

/** Scroll to the end in viewport-sized jumps so lazy content loads, then back to the top. */
async function scrollThrough(page) {
	await page.evaluate(async () => {
		const step = Math.max(window.innerHeight, 300);
		for (let y = 0; y < document.documentElement.scrollHeight; y += step) {
			window.scrollTo(0, y);
			await new Promise((r) => setTimeout(r, 60));
		}
		window.scrollTo(0, 0);
	});
}

const DOM_MAX_ELEMENTS = 4000;
const DOM_TEXT_MAX = 120;

/**
 * The boxes of the page's visible elements, in CSS px from the top-left of the whole page. Runs in
 * the page; reads only (no clicks, no network). Elements with no box, `display: none` and
 * `visibility: hidden` ones are left out; `script`/`style` never appear.
 */
function collectDom([maxElements, textMax]) {
	const SKIP = new Set(["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE", "META", "LINK", "HEAD", "TITLE", "BR", "WBR", "PATH", "DEFS"]);
	const IMPLICIT = {
		A: (e) => (e.hasAttribute("href") ? "link" : null),
		BUTTON: () => "button",
		H1: () => "heading", H2: () => "heading", H3: () => "heading",
		H4: () => "heading", H5: () => "heading", H6: () => "heading",
		INPUT: (e) => ({ checkbox: "checkbox", radio: "radio", button: "button", submit: "button", range: "slider" })[e.type] || "textbox",
		TEXTAREA: () => "textbox",
		SELECT: () => "combobox",
		IMG: () => "img",
		NAV: () => "navigation",
		MAIN: () => "main",
		HEADER: () => "banner",
		FOOTER: () => "contentinfo",
		ASIDE: () => "complementary",
		FORM: () => "form",
		UL: () => "list", OL: () => "list", LI: () => "listitem",
		TABLE: () => "table",
		DIALOG: () => "dialog",
	};
	const clip = (s) => {
		const t = (s || "").replace(/\s+/g, " ").trim();
		return t.length > textMax ? t.slice(0, textMax) + "…" : t;
	};
	const cssEscape = (s) => (window.CSS && CSS.escape ? CSS.escape(s) : s.replace(/[^a-zA-Z0-9_-]/g, "\\$&"));
	const unique = (sel) => {
		try {
			return document.querySelectorAll(sel).length === 1;
		} catch {
			return false;
		}
	};
	// The shortest selector that finds exactly this element and does not depend on generated class
	// names: data-testid, then id, then a chain of tag:nth-of-type up to the nearest anchor.
	const selectorOf = (el) => {
		const tid = el.getAttribute("data-testid");
		if (tid) {
			const s = `[data-testid="${tid.replace(/"/g, '\\"')}"]`;
			if (unique(s)) return s;
		}
		if (el.id) {
			const s = `#${cssEscape(el.id)}`;
			if (unique(s)) return s;
		}
		const parts = [];
		for (let cur = el; cur && cur.nodeType === 1 && cur !== document.documentElement; cur = cur.parentElement) {
			if (cur !== el && cur.id && unique(`#${cssEscape(cur.id)}`)) {
				parts.unshift(`#${cssEscape(cur.id)}`);
				break;
			}
			const tag = cur.tagName.toLowerCase();
			const same = cur.parentElement ? [...cur.parentElement.children].filter((c) => c.tagName === cur.tagName) : [cur];
			parts.unshift(same.length > 1 ? `${tag}:nth-of-type(${same.indexOf(cur) + 1})` : tag);
			if (cur === document.body) break;
		}
		return parts.join(" > ");
	};
	const nameOf = (el) => {
		const aria = el.getAttribute("aria-label");
		if (aria) return clip(aria);
		const by = el.getAttribute("aria-labelledby");
		if (by) {
			const t = by.split(/\s+/).map((id) => document.getElementById(id)?.textContent || "").join(" ");
			if (t.trim()) return clip(t);
		}
		if (el.tagName === "IMG") return clip(el.getAttribute("alt"));
		if (el.labels && el.labels.length) return clip(el.labels[0].textContent);
		if (["BUTTON", "A", "SUMMARY"].includes(el.tagName) || /^H[1-6]$/.test(el.tagName)) return clip(el.textContent);
		return clip(el.getAttribute("title") || el.getAttribute("placeholder"));
	};
	const ownText = (el) => {
		let t = "";
		for (const n of el.childNodes) if (n.nodeType === 3) t += n.textContent + " ";
		return clip(t);
	};
	const sx = window.scrollX, sy = window.scrollY;
	const out = [];
	const walk = (el, depth) => {
		if (out.length >= maxElements || SKIP.has(el.tagName) || el.namespaceURI !== "http://www.w3.org/1999/xhtml") return;
		const cs = getComputedStyle(el);
		if (cs.display === "none") return;
		const r = el.getBoundingClientRect();
		if (cs.visibility !== "hidden" && r.width > 0 && r.height > 0) {
			const explicit = el.getAttribute("role");
			const role = explicit || (IMPLICIT[el.tagName] ? IMPLICIT[el.tagName](el) : null);
			const data = {};
			for (const a of el.attributes) if (a.name.startsWith("data-") && a.name !== "data-testid") data[a.name.slice(5)] = clip(a.value);
			out.push({
				tag: el.tagName.toLowerCase(),
				role: role || null,
				name: nameOf(el) || null,
				text: ownText(el) || null,
				testid: el.getAttribute("data-testid") || null,
				data,
				selector: selectorOf(el),
				x: Math.round((r.left + sx) * 10) / 10,
				y: Math.round((r.top + sy) * 10) / 10,
				w: Math.round(r.width * 10) / 10,
				h: Math.round(r.height * 10) / 10,
				depth,
				main: el.tagName === "MAIN" || explicit === "main",
			});
		}
		for (const c of el.children) walk(c, depth + 1);
	};
	if (document.body) walk(document.body, 0);
	const de = document.documentElement;
	return { page_w: Math.max(de.scrollWidth, window.innerWidth), page_h: Math.max(de.scrollHeight, window.innerHeight), elements: out };
}

/**
 * Whether `browser` sends a request for a loopback address to its proxy and not straight out. A canary server on
 * 127.0.0.1 belongs to this process, not to the crewmate the guard serves, so the guard refuses it: the canary seeing
 * a connection means the engine bypassed the proxy for loopback (as a browser may by default), and nothing it loads
 * could be decided. Every spelling is tried: `localhost` is special-cased by some engines, and `[::1]` and
 * `127.0.0.2` are loopback that a rule written for `127.0.0.1` alone does not cover (security review 5, S-3). The
 * canary listens on every address (`::`, dual-stack, or `0.0.0.0` where the machine has no IPv6) to see all four.
 */
async function proxyIsUsed(browser, firewalled) {
	let hits = 0;
	const canary = createServer((_req, res) => {
		hits++;
		res.end("canary");
	});
	await new Promise((resolve) => canary.listen(0, resolve));
	const { port } = canary.address();
	const page = await browser.newPage({});
	try {
		for (const host of ["127.0.0.1", "localhost", "[::1]", "127.0.0.2"]) {
			await page.goto(`http://${host}:${port}/`, 8_000).catch(() => {});
		}
	} finally {
		await page.close().catch(() => {});
		canary.closeAllConnections();
		await new Promise((resolve) => canary.close(resolve));
	}
	return firewalled ? hits > 0 : hits === 0;
}

async function shot(browser, spec, engine, width, theme) {
	const base = { engine, width, theme };
	const stepTimeout = spec.timeouts?.step ?? STEP_TIMEOUT_MS;
	let page;
	try {
		page = await browser.newPage({ width, theme });
		// Before the first navigation, so the layout shifts of the load itself are recorded.
		if (spec.checks) await page.addInitScript(observeShifts);
		if (spec.slow_network) await page.slowDown(SLOW_DELAY_MS);
		await page.goto(spec.url);
		for (const step of spec.steps ?? []) await runStep(page, step, stepTimeout);
		if (spec.full_page) await scrollThrough(page);
		const path = join(spec.out_dir, `${engine}-${width}px-${theme}.png`);
		await page.screenshot(path, { fullPage: !!spec.full_page, width });
		const out = { ...base, path };
		// After the screenshot: the page is where the picture shows it (scrolled back to the top), and
		// the detectors' key presses cannot show in it.
		if (spec.dom) {
			await page.evaluate(() => window.scrollTo(0, 0));
			const found = await page.evaluate(collectDom, [DOM_MAX_ELEMENTS, DOM_TEXT_MAX]);
			out.dom = join(spec.out_dir, `${engine}-${width}px-${theme}.dom.json`);
			writeFileSync(out.dom, JSON.stringify({ url: await page.evaluate(() => location.href), width, ...found }));
		}
		if (spec.checks) {
			out.findings = join(spec.out_dir, `${engine}-${width}px-${theme}.findings.json`);
			writeFileSync(out.findings, JSON.stringify(await detect(page)));
		}
		return out;
	} catch (e) {
		return { ...base, error: String(e && e.message ? e.message : e).split("\n")[0] };
	} finally {
		await page?.close().catch(() => {});
	}
}

/**
 * Start `engine` with its own sandbox on. When the kernel does not let this user start one (user namespaces off, or an
 * AppArmor profile that restricts them: Ubuntu 24.04's default) it is started again without (not under
 * `sandbox_required`: it fails), and `sandboxed` says which it got. Any other failure is the launch's own.
 */
async function start(engine, spec, sandboxed, reasons) {
	if (!ENGINES[engine]) throw new Error(`there is no ${engine} engine here (${Object.keys(ENGINES).join(", ")})`);
	const timeout = spec.timeouts?.navigation ?? NAV_TIMEOUT_MS;
	// `<-loopback>`: Chromium never sends loopback through a proxy otherwise. In the crewmate's own network namespace
	// (`spec.netns`) loopback is the crewmate's own: its dev server is reached directly, and nothing of the host is there.
	const args = spec.proxy ? [`--proxy-server=${spec.proxy}`, ...(spec.netns ? [] : ["--proxy-bypass-list=<-loopback>"])] : [];
	try {
		const browser = await ENGINES[engine](args, timeout);
		sandboxed[engine] = true;
		return browser;
	} catch (e) {
		const why = String(e.message).split("\n").find((l) => NO_SANDBOX.test(l));
		if (!why) throw e;
		sandboxed[engine] = false;
		reasons[engine] = why.trim().slice(0, 300);
		// The report still says why the sandbox is off, so hostd audits it and answers with the policy's message
		// (`runas.rs`).
		if (spec.sandbox_required) throw e;
		return ENGINES[engine]([...args, "--no-sandbox"], timeout);
	}
}

const spec = JSON.parse(await readStdin());
mkdirSync(spec.out_dir, { recursive: true });
const shots = [];
const sandboxed = {};
const reasons = {};
for (const engine of spec.engines) {
	let browser;
	try {
		browser = await start(engine, spec, sandboxed, reasons);
		// The canary is a server of this process. Run as the crew user (not `firewalled`) the proxy refuses it, so a request
		// that arrives proves a bypass. Run as the crewmate it is the crewmate's own server and the proxy serves it, while the
		// crewmate's chain drops a direct connection to loopback: so a request that arrives proves the browser used the proxy,
		// and none arriving means it did not (or the proxy refused it).
		if (spec.proxy && !spec.netns && !(await proxyIsUsed(browser, !!spec.firewalled)))
			throw new Error(`${engine} does not send loopback addresses through the network guard, so nothing it loads can be checked`);
	} catch (e) {
		await browser?.close();
		const error = String(e && e.message ? e.message : e).split("\n")[0];
		for (const width of spec.widths)
			for (const theme of spec.themes) shots.push({ engine, width, theme, error });
		continue;
	}
	for (const width of spec.widths)
		for (const theme of spec.themes)
			shots.push(await shot(browser, spec, engine, width, theme));
	await browser.close();
}
process.stdout.write(`\n${JSON.stringify({ shots, sandbox: sandboxed, sandbox_reason: reasons })}\n`);
