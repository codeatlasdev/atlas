// The browser behind the capture runner: chrome-headless-shell driven over the DevTools protocol on a pipe
// (`--remote-debugging-pipe`: no TCP port that another user of the server could open). No packages.
//
// Every command has a deadline, and the browser or a page's renderer dying fails what waits on it, so a capture
// ends with a reason instead of hanging until hostd kills the runner.

import { spawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const FLAGS = [
	"--remote-debugging-pipe",
	"--headless",
	"--no-first-run",
	"--no-default-browser-check",
	// Never the login keychain (macOS asks the person for a password otherwise).
	"--use-mock-keychain",
	"--password-store=basic",
	"--hide-scrollbars",
	"--mute-audio",
	"--force-color-profile=srgb",
	// Nothing but the page talks to the network.
	"--disable-background-networking",
	"--disable-component-update",
	"--disable-breakpad",
	"--disable-sync",
	"--disable-default-apps",
	"--disable-extensions",
	"--disable-dev-shm-usage",
	"--disable-features=HttpsUpgrades,PaintHolding,OptimizationHints,MediaRouter",
	// A machine with a mouse, so `(hover: hover)` pages render as on a desktop.
	"--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4",
];

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Start `executable`; rejects with what it printed when it does not come up. */
export async function launch(executable, { args = [], timeout }) {
	const profile = mkdtempSync(join(tmpdir(), "atlas-capture-"));
	const child = spawn(executable, [...FLAGS, `--user-data-dir=${profile}`, ...args], {
		stdio: ["ignore", "ignore", "pipe", "pipe", "pipe"],
	});
	const [, , stderr, input, output] = child.stdio;
	let said = "";
	stderr.setEncoding("utf8").on("data", (d) => (said = (said + d).slice(-8192)));

	let lastId = 0;
	let dead = null;
	/** id -> {session, settle} */
	const waiting = new Map();
	/** {session, method, settle} and, for `on`, {session, method, handle} */
	const listeners = new Set();
	const fail = (error, session) => {
		for (const [id, w] of waiting)
			if (!session || w.session === session) {
				waiting.delete(id);
				w.settle(error);
			}
		for (const l of listeners)
			if (l.settle && (!session || l.session === session)) {
				listeners.delete(l);
				l.settle(error);
			}
	};

	let parts = [];
	output.setEncoding("utf8").on("data", (chunk) => {
		const pieces = chunk.split("\0");
		for (let i = 0; i < pieces.length; i++) {
			parts.push(pieces[i]);
			if (i === pieces.length - 1) break;
			const message = JSON.parse(parts.join(""));
			parts = [];
			if (message.id) {
				const w = waiting.get(message.id);
				waiting.delete(message.id);
				w?.settle(message.error ? new Error(message.error.message) : null, message.result);
				continue;
			}
			if (message.method === "Inspector.targetCrashed") fail(new Error("the page crashed"), message.sessionId);
			for (const l of listeners) {
				if (l.method !== message.method || l.session !== message.sessionId) continue;
				if (l.handle) l.handle(message.params);
				else {
					listeners.delete(l);
					l.settle(null, message.params);
				}
			}
		}
	});
	input.on("error", () => {});
	const exited = new Promise((done) => {
		const gone = (why) => {
			dead ??= new Error(`the browser stopped (${why})`);
			fail(dead);
			done();
		};
		child.once("error", (e) => gone(e.message));
		child.once("exit", (code, signal) => gone(signal ?? `exit ${code}`));
	});

	/** A promise for `register(settle)`, rejected after `ms` with `what`. */
	const deadline = (ms, what, register) =>
		new Promise((resolve, reject) => {
			if (dead) return reject(dead);
			const timer = setTimeout(() => reject(new Error(`${what} took more than ${ms} ms`)), ms);
			register((error, value) => {
				clearTimeout(timer);
				error ? reject(error) : resolve(value);
			});
		});
	const send = (method, params = {}, session, ms = timeout) =>
		deadline(ms, method, (settle) => {
			const id = ++lastId;
			waiting.set(id, { session, settle });
			input.write(`${JSON.stringify({ id, method, params, sessionId: session })}\0`);
		});

	const close = async () => {
		if (!dead) await send("Browser.close", {}, undefined, 5000).catch(() => {});
		const kill = setTimeout(() => child.kill("SIGKILL"), 5000);
		await exited;
		clearTimeout(kill);
		rmSync(profile, { recursive: true, force: true });
	};

	try {
		await send("Browser.getVersion");
	} catch (e) {
		child.kill("SIGKILL");
		await exited;
		rmSync(profile, { recursive: true, force: true });
		// stderr may still be in flight when the process is reaped.
		await sleep(50);
		throw new Error(`the browser did not start: ${said.trim() || e.message}`);
	}

	/** A tab of its own browser context (no cookies or storage shared between cells). */
	const newPage = async ({ width, height = 900, theme = "light", navigationTimeout = timeout }) => {
		const { browserContextId } = await send("Target.createBrowserContext");
		// Born at its final size: a page resized while it loads (the override below can reach the new renderer late)
		// has its layout shifts marked as caused by input, and the `cls` detector would miss them.
		const size = width ? { width, height } : {};
		const { targetId } = await send("Target.createTarget", { url: "about:blank", browserContextId, ...size });
		const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
		const cdp = (method, params, ms) => send(method, params, sessionId, ms);
		const on = (method, handle) => listeners.add({ session: sessionId, method, handle });
		await cdp("Page.enable");
		await cdp("Inspector.enable");
		// A dialog blocks the page until someone answers: dismissed (leaving the page is allowed).
		on("Page.javascriptDialogOpening", ({ type }) =>
			cdp("Page.handleJavaScriptDialog", { accept: type === "beforeunload" }).catch(() => {}),
		);
		if (width) {
			await cdp("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
			await cdp("Emulation.setEmulatedMedia", {
				features: [
					{ name: "prefers-color-scheme", value: theme },
					{ name: "prefers-reduced-motion", value: "reduce" },
				],
			});
		}

		/** Run `fn(arg)` in the page and return its value. */
		const evaluate = async (fn, arg, ms) => {
			const r = await cdp(
				"Runtime.evaluate",
				{ expression: `(${fn})(${JSON.stringify(arg) ?? ""})`, awaitPromise: true, returnByValue: true },
				ms,
			);
			if (r.exceptionDetails) {
				const text = r.exceptionDetails.exception?.description ?? r.exceptionDetails.text;
				throw new Error(text.split("\n")[0]);
			}
			return r.result.value;
		};

		const press = async (chord) => {
			for (const type of ["keyDown", "keyUp"]) await cdp("Input.dispatchKeyEvent", { type, ...keyEvent(chord, type) });
		};

		/** Wait until `selector` is visible (and, to `act` on it, enabled, still and on top); its centre. */
		const locate = async (selector, act, ms) => {
			const end = Date.now() + ms;
			let state = "not found";
			for (;;) {
				let found;
				try {
					found = await evaluate(probe, { selector, act }, Math.max(end - Date.now(), 1));
				} catch {
					// A navigation replaced the document under the probe: look again in the new one.
					if (dead) throw dead;
				}
				if (found?.invalid)
					throw new Error(`"${selector}" is not a CSS selector: capture steps take CSS selectors only (no text=, :has-text(), >>)`);
				if (found?.at) return found.at;
				state = found?.state ?? state;
				if (Date.now() >= end) throw new Error(`no element to use for "${selector}" after ${ms} ms: ${state}`);
				await sleep(50);
			}
		};

		return {
			evaluate,
			keyboard: { press },
			addInitScript: (fn) => cdp("Page.addScriptToEvaluateOnNewDocument", { source: `(${fn})()` }),
			/** Hold every request back for `ms`. */
			async slowDown(ms) {
				on("Fetch.requestPaused", ({ requestId }) =>
					setTimeout(() => cdp("Fetch.continueRequest", { requestId }).catch(() => {}), ms),
				);
				await cdp("Fetch.enable", { patterns: [{ urlPattern: "*" }] });
			},
			/** Navigate and wait for `load`. */
			async goto(url, ms = navigationTimeout) {
				const loaded = deadline(ms, `loading ${url}`, (settle) =>
					listeners.add({ session: sessionId, method: "Page.loadEventFired", settle }),
				);
				loaded.catch(() => {});
				const r = await cdp("Page.navigate", { url }, ms);
				if (r.errorText) throw new Error(`${r.errorText} at ${url}`);
				if (r.loaderId) await loaded;
			},
			waitForSelector: (selector, ms) => locate(selector, false, ms),
			async click(selector, ms) {
				const at = await locate(selector, true, ms);
				for (const type of ["mouseMoved", "mousePressed", "mouseReleased"])
					await cdp("Input.dispatchMouseEvent", { type, ...at, button: "left", clickCount: 1 });
			},
			async fill(selector, text, ms) {
				await locate(selector, true, ms);
				const how = await evaluate(focusForFill, { selector, text });
				if (how === "no") throw new Error(`"${selector}" is not something text can be typed into`);
				if (how === "set") return;
				if (text) await cdp("Input.insertText", { text });
				else await press("Delete");
			},
			/** PNG of the viewport, or of the whole page. */
			async screenshot(path, { fullPage, width }) {
				let params = {};
				if (fullPage) {
					const { cssContentSize: size } = await cdp("Page.getLayoutMetrics");
					const clip = { x: 0, y: 0, width: Math.max(width, Math.ceil(size.width)), height: Math.ceil(size.height), scale: 1 };
					params = { captureBeyondViewport: true, clip };
				}
				const { data } = await cdp("Page.captureScreenshot", params);
				writeFileSync(path, Buffer.from(data, "base64"));
			},
			close: () => send("Target.disposeBrowserContext", { browserContextId }),
		};
	};

	return { newPage, close };
}

// ── In the page ─────────────────────────────────────────────────────────────────────────────────

/** Whether the first match of `selector` can be seen and, to `act` on it, used where it is. */
async function probe({ selector, act }) {
	let el;
	try {
		el = document.querySelector(selector);
	} catch {
		return { invalid: true };
	}
	if (!el) return { state: "not found" };
	if (act) el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
	const box = () => el.getBoundingClientRect();
	const first = box();
	if (!first.width || !first.height || getComputedStyle(el).visibility !== "visible") return { state: "not visible" };
	if (!act) return { at: { x: 0, y: 0 } };
	if (el.matches(":disabled")) return { state: "disabled" };
	await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
	const r = box();
	if (r.x !== first.x || r.y !== first.y || r.width !== first.width || r.height !== first.height) return { state: "still moving" };
	const x = r.x + r.width / 2;
	const y = r.y + r.height / 2;
	let hit = document.elementFromPoint(x, y);
	while (hit?.shadowRoot) {
		const deeper = hit.shadowRoot.elementFromPoint(x, y);
		if (!deeper || deeper === hit) break;
		hit = deeper;
	}
	for (let at = hit; at; at = at.parentNode ?? at.host) if (at === el || at.control === el) return { at: { x, y } };
	return { state: `covered by <${hit?.tagName.toLowerCase() ?? "nothing"}>` };
}

/** Focus `selector` with its text selected, so that typing replaces it. Controls with no text to type take the value. */
function focusForFill({ selector, text }) {
	const el = document.querySelector(selector);
	const set = ["color", "date", "datetime-local", "month", "range", "time", "week"];
	if (el instanceof HTMLInputElement && set.includes(el.type)) {
		el.focus();
		el.value = text;
		el.dispatchEvent(new Event("input", { bubbles: true }));
		el.dispatchEvent(new Event("change", { bubbles: true }));
		return "set";
	}
	const typed = el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement && !["button", "checkbox", "file", "radio", "reset", "submit", "image", "hidden"].includes(el.type));
	if (typed && !el.readOnly) {
		el.focus();
		el.select();
		return "type";
	}
	if (el.isContentEditable) {
		el.focus();
		getSelection().selectAllChildren(el);
		return "type";
	}
	return "no";
}

// ── Keys ────────────────────────────────────────────────────────────────────────────────────────

const MODIFIERS = { Alt: 1, Control: 2, Meta: 4, Shift: 8 };
/** name -> [Windows virtual key code, what it types, `code` when not the name] */
const KEYS = {
	Alt: [18, "", "AltLeft"],
	ArrowDown: [40],
	ArrowLeft: [37],
	ArrowRight: [39],
	ArrowUp: [38],
	Backspace: [8],
	Control: [17, "", "ControlLeft"],
	Delete: [46],
	End: [35],
	Enter: [13, "\r"],
	Escape: [27],
	Home: [36],
	Insert: [45],
	Meta: [91, "", "MetaLeft"],
	PageDown: [34],
	PageUp: [33],
	Shift: [16, "", "ShiftLeft"],
	Space: [32, " "],
	Tab: [9],
	...Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`F${i + 1}`, [112 + i]])),
};

/** The DevTools event of `"Enter"`, `"a"`, `"Control+Shift+K"`: `KeyboardEvent.key` names joined by `+`. */
function keyEvent(chord, type) {
	const names = chord === "+" ? ["+"] : chord.split("+");
	let name = names.pop();
	let modifiers = 0;
	for (const m of names) {
		if (!MODIFIERS[m]) throw new Error(`unknown modifier "${m}" in "${chord}" (Alt, Control, Meta, Shift)`);
		modifiers |= MODIFIERS[m];
	}
	if (name === " ") name = "Space";
	let [vk, text, code] = KEYS[name] ?? [];
	let key = name === "Space" ? " " : name;
	if (vk === undefined) {
		if ([...name].length !== 1) throw new Error(`unknown key "${name}"`);
		text = modifiers & MODIFIERS.Shift ? name.toUpperCase() : name;
		key = text;
		const upper = name.toUpperCase();
		code = /[A-Z]/.test(upper) ? `Key${upper}` : /[0-9]/.test(upper) ? `Digit${upper}` : "";
		vk = code ? upper.charCodeAt(0) : 0;
	}
	// With Control or Meta held a key types nothing.
	const typed = type === "keyDown" && !(modifiers & (MODIFIERS.Control | MODIFIERS.Meta)) ? text : "";
	return { key, code: code ?? name, modifiers, windowsVirtualKeyCode: vk, ...(typed ? { text: typed } : {}) };
}
