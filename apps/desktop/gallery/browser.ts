/**
 * The browser the gallery drives: `Bun.WebView`, WebKit on macOS and the installed Chrome elsewhere
 * (`GALLERY_BACKEND=chrome` picks Chrome on macOS too). No other file of the gallery knows which.
 */

/** The part of `Bun.WebView` used here; the app's types do not include Bun's. */
interface View {
	navigate(url: string): Promise<void>;
	evaluate(expression: string): Promise<unknown>;
	click(x: number, y: number): Promise<void>;
	type(text: string): Promise<void>;
	press(key: string): Promise<void>;
	screenshot(): Promise<Blob>;
	close(): void;
}
declare const Bun: {
	WebView: {
		new (options: {
			width: number;
			height: number;
			backend: "webkit" | { type: "chrome"; url: false };
			console: (type: string, ...args: unknown[]) => void;
		}): View;
		closeAll(): void;
	};
	write(path: string, data: Blob): Promise<number>;
	sleep(ms: number): Promise<void>;
};

/** An element of the page. */
export interface Handle {
	evaluate<R>(read: (element: HTMLElement) => R): Promise<R>;
	click(timeoutMs?: number): Promise<void>;
	fill(text: string): Promise<void>;
	press(key: string): Promise<void>;
}

/** A page of its own: no storage or globals shared with another. */
export interface Tab {
	goto(url: string): Promise<void>;
	waitForGlobal(name: string, timeoutMs: number): Promise<void>;
	/** Runs in the page; the argument and the result travel as JSON. */
	evaluate<R>(read: () => R): Promise<Awaited<R>>;
	evaluate<R, A>(read: (arg: A) => R, arg: A): Promise<Awaited<R>>;
	/** The element the page's function picks, or null. */
	element<A>(pick: (arg: A) => unknown, arg: A): Promise<Handle | null>;
	press(key: string): Promise<void>;
	/** Console errors and uncaught errors, as text with their stack (the page forwards the latter: `main.ts`). */
	onError(report: (text: Promise<string>) => void): void;
	screenshot(path: string): Promise<void>;
	close(): Promise<void>;
}

export interface Browser {
	open(size: { width: number; height: number }): Promise<Tab>;
	close(): Promise<void>;
}

/** No answer for this long is a browser that died or hangs: the slowest of 6714 healthy answers took 0.5 s. */
const DEADLINE_MS = 30_000;

async function answered<T>(what: string, call: Promise<T>, within = DEADLINE_MS): Promise<T> {
	const late = Promise.withResolvers<never>();
	const timer = setTimeout(
		() => late.reject(new Error(`the browser did not answer (${what}) in ${within / 1000} s`)),
		within,
	);
	try {
		return await Promise.race([call, late.promise]);
	} finally {
		clearTimeout(timer);
	}
}

/** What a page logged: Chrome hands over protocol objects, WebKit the values themselves. */
const logged = (args: unknown[]) =>
	args.map((a) => (a && typeof a === "object" && "value" in a ? String(a.value) : String(a))).join(" ");

/** The elements a page keeps for us in `__held`, driven by their number there. */
function handles(view: InstanceType<typeof Bun.WebView>, run: <R>(expression: string) => Promise<R>) {
	return (slot: number): Handle => {
		const element = `window.__held[${slot}]`;
		return {
			evaluate: (read) => run(`(${read})(${element})`),
			async fill(text) {
				await run(`((e) => { e.focus(); e.select?.(); })(${element})`);
				await answered("type", view.type(text));
			},
			async press(key) {
				await run(`${element}.focus()`);
				await answered(`press ${key}`, view.press(key));
			},
			async click(timeoutMs = 2000) {
				const deadline = Date.now() + timeoutMs;
				for (let attempt = 0; ; attempt++) {
					// Something fixed may sit over one scroll position and not another.
					const block = ["nearest", "center", "start", "end"][attempt % 4];
					// Where a pointer would land, or what is in the way.
					const at = await run<[number, number] | string>(`((e) => {
						if (!e.isConnected) return "it left the page";
						e.scrollIntoView({ block: ${JSON.stringify(block)}, inline: "nearest" });
						const r = e.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2;
						const hit = document.elementFromPoint(x, y);
						if (hit && (e === hit || e.contains(hit) || e.labels?.[0]?.contains(hit))) return [x, y];
						// A row's actions that show under the pointer or with the focus inside the row: reach them by focus.
						if (getComputedStyle(e).pointerEvents === "none") e.focus({ preventScroll: true });
						return "covered by " + (hit?.outerHTML.slice(0, 80) ?? "nothing");
					})(${element})`);
					if (Array.isArray(at)) return answered("click", view.click(at[0], at[1]));
					if (Date.now() > deadline) throw new Error(at);
					await Bun.sleep(50);
				}
			},
		};
	};
}

export async function launch(): Promise<Browser> {
	const chrome = process.env.GALLERY_BACKEND === "chrome" || process.platform !== "darwin";
	return {
		close: async () => Bun.WebView.closeAll(),
		async open(size) {
			let report: (text: Promise<string>) => void = () => {};
			const view = new Bun.WebView({
				...size,
				backend: chrome ? { type: "chrome", url: false } : "webkit",
				console: (type, ...args) => {
					if (type === "error") report(Promise.resolve(logged(args)));
				},
			});
			const run = <R>(expression: string) => answered("evaluate", view.evaluate(expression)) as Promise<R>;
			const press = (key: string) => answered(`press ${key}`, view.press(key));

			const handle = handles(view, run);
			let been = false;
			return {
				async goto(url) {
					// What the page before still loads fails as it is left, and no event tells it so: it is told here (`main.ts`).
					if (been) await run("window.__left = true");
					been = true;
					// The page is served from this machine: a load this long is a navigation WebKit dropped (`run.ts` asks again).
					await answered("goto", view.navigate(url), 20_000);
				},
				async waitForGlobal(name, timeoutMs) {
					const deadline = Date.now() + timeoutMs;
					while (!(await run<boolean>(`${JSON.stringify(name)} in window`))) {
						if (Date.now() > deadline) throw new Error(`window.${name} did not appear`);
						await Bun.sleep(20);
					}
				},
				evaluate: <R, A>(read: (arg: A) => R, arg?: A) =>
					run<Awaited<R>>(`(${read})(${arg === undefined ? "" : JSON.stringify(arg)})`),
				async element(pick, arg) {
					const slot = await run<number | null>(`((e) =>
						e instanceof Element ? (window.__held ??= []).push(e) - 1 : null)((${pick})(${JSON.stringify(arg)}))`);
					return slot === null ? null : handle(slot);
				},
				press,
				onError: (to) => (report = to),
				screenshot: async (path) =>
					void (await Bun.write(path, await answered("screenshot", view.screenshot(), 20_000))),
				close: async () => view.close(),
			};
		},
	};
}
